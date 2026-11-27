use std::collections::BTreeMap;
use std::fmt::Write as _;

use reqwest::Url;
use thiserror::Error;

use crate::body::{Body, PartValue};
use crate::http::{Auth, Request, Row};
use crate::template::{Protection, sensitive_name, sensitive_url};

pub struct Variable {
    pub value: String,
    pub sensitive: bool,
}

pub type Values = BTreeMap<String, Variable>;

pub struct Resolved {
    pub request: Request,
    pub sensitive: bool,
    pub origin_sensitive: bool,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("A variable expression is malformed. Use {{{{name}}}}.")]
    Malformed,
    #[error("No value is available for variable “{0}”.")]
    Missing(String),
    #[error("Variable “{0}” contains another variable expression.")]
    Nested(String),
    #[error("A URL variable cannot be used in this part of the URL.")]
    UrlValue,
    #[error("A JSON variable outside a string must contain a valid JSON value.")]
    JsonValue,
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub fn resolve(
    request: Request,
    protection: Protection,
    values: &Values,
) -> Result<Resolved, Error> {
    resolve_with(request, protection, |key| {
        values.get(key).map(|var| Variable {
            value: var.value.clone(),
            sensitive: var.sensitive,
        })
    })
}

pub fn resolve_with(
    mut request: Request,
    protection: Protection,
    lookup: impl FnMut(&str) -> Option<Variable>,
) -> Result<Resolved, Error> {
    let mut resolver = Resolver {
        lookup,
        cache: BTreeMap::new(),
        sensitive: protection.url,
    };
    request.url = resolver.expand(&request.url, Context::Url)?;
    let origin_sensitive = resolver.sensitive;
    resolver.sensitive |=
        protection.body || !matches!(request.auth, Auth::None) || sensitive_url(&request.url);
    resolver.rows(&mut request.params)?;
    resolver.rows(&mut request.headers)?;
    match &mut request.body {
        Body::None | Body::Binary(_) => {}
        Body::Json(text) => *text = resolver.expand(text, Context::Json)?,
        Body::Text(text) => *text = resolver.expand(text, Context::Plain)?,
        Body::Form(rows) => resolver.rows(rows)?,
        Body::Multipart(fields) => {
            for field in fields.iter_mut().filter(|field| field.enabled) {
                field.name = resolver.expand(&field.name, Context::Plain)?;
                if let PartValue::Text(value) = &mut field.value {
                    resolver.sensitive |= sensitive_name(&field.name);
                    *value = resolver.expand(value, Context::Plain)?;
                }
            }
        }
    }
    match &mut request.auth {
        Auth::None => {}
        Auth::Bearer(token) => *token = resolver.expand(token, Context::Plain)?,
        Auth::Basic { username, password } => {
            *username = resolver.expand(username, Context::Plain)?;
            *password = resolver.expand(password, Context::Plain)?;
        }
        Auth::ApiHeader { name, value } | Auth::ApiQuery { name, value } => {
            *name = resolver.expand(name, Context::Plain)?;
            *value = resolver.expand(value, Context::Plain)?;
        }
    }
    Ok(Resolved {
        request,
        sensitive: resolver.sensitive,
        origin_sensitive,
    })
}

pub fn plain_http_outside_loopback(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "http"
            && url.host_str().is_some_and(|host| {
                !host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                    && !host
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|address| address.is_loopback())
            })
    })
}

#[derive(Clone, Copy)]
enum Context {
    Plain,
    Url,
    Json,
}

struct Resolver<F> {
    lookup: F,
    cache: Values,
    sensitive: bool,
}

impl<F: FnMut(&str) -> Option<Variable>> Resolver<F> {
    fn expand(&mut self, mut text: &str, context: Context) -> Result<String, Error> {
        if !text.contains("{{") {
            return Ok(text.to_owned());
        }
        let mut result = String::with_capacity(text.len());
        let mut quoted = false;
        let mut escaped = false;
        while let Some((prefix, placeholder)) = text.split_once("{{") {
            if matches!(context, Context::Json) {
                for byte in prefix.bytes() {
                    if escaped {
                        escaped = false;
                    } else if quoted && byte == b'\\' {
                        escaped = true;
                    } else if byte == b'"' {
                        quoted = !quoted;
                    }
                }
            }
            result.push_str(prefix);
            let (name, suffix) = placeholder.split_once("}}").ok_or(Error::Malformed)?;
            if !valid_name(name) {
                return Err(Error::Malformed);
            }
            if !self.cache.contains_key(name) {
                let value = (self.lookup)(name).ok_or_else(|| Error::Missing(name.to_owned()))?;
                self.cache.insert(name.to_owned(), value);
            }
            let variable = &self.cache[name];
            if variable.value.contains("{{") {
                return Err(Error::Nested(name.to_owned()));
            }
            self.sensitive |= variable.sensitive;
            match context {
                Context::Plain => result.push_str(&variable.value),
                Context::Url => append_url_value(&mut result, &variable.value, suffix)?,
                Context::Json if quoted && !escaped => {
                    let encoded =
                        serde_json::to_string(&variable.value).map_err(|_| Error::JsonValue)?;
                    result.push_str(&encoded[1..encoded.len() - 1]);
                }
                Context::Json if !quoted => {
                    let _: serde_json::Value =
                        serde_json::from_str(&variable.value).map_err(|_| Error::JsonValue)?;
                    result.push_str(&variable.value);
                }
                Context::Json => return Err(Error::JsonValue),
            }
            text = suffix;
        }
        result.push_str(text);
        Ok(result)
    }

    fn rows(&mut self, rows: &mut [Row]) -> Result<(), Error> {
        for row in rows.iter_mut().filter(|row| row.enabled) {
            row.name = self.expand(&row.name, Context::Plain)?;
            self.sensitive |= row.sensitive || sensitive_name(&row.name);
            row.value = self.expand(&row.value, Context::Plain)?;
        }
        Ok(())
    }
}

fn append_url_value(url: &mut String, value: &str, suffix: &str) -> Result<(), Error> {
    if url.is_empty() && value.contains("://") {
        let parsed = Url::parse(value).map_err(|_| Error::UrlValue)?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || (!suffix.is_empty() && (parsed.query().is_some() || parsed.fragment().is_some()))
        {
            return Err(Error::UrlValue);
        }
        url.push_str(value);
    } else if url.is_empty() && suffix.starts_with("://") {
        if !matches!(value, "http" | "https") {
            return Err(Error::UrlValue);
        }
        url.push_str(value);
    } else if url
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.contains(['/', '?', '#']))
    {
        if value.is_empty()
            || !value
                .chars()
                .all(|c| c.is_alphanumeric() || ".-:[]".contains(c))
        {
            return Err(Error::UrlValue);
        }
        url.push_str(value);
    } else {
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                url.push(char::from(byte));
            } else {
                let _ = write!(url, "%{byte:02X}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str, sensitive: bool) -> Variable {
        Variable {
            value: text.into(),
            sensitive,
        }
    }

    #[test]
    fn replaces_variables_once_with_url_and_json_escaping() {
        let values = Values::from([
            ("base".into(), value("https://fixture.test", false)),
            ("id".into(), value("x/y?z&", false)),
            ("name".into(), value("hà \"nội", false)),
            ("enabled".into(), value("true", false)),
            ("key".into(), value("fixture-auth", true)),
        ]);
        let request = Request {
            url: "{{base}}/v1/{{id}}?name={{name}}".into(),
            params: vec![Row {
                enabled: false,
                name: "disabled".into(),
                value: "{{missing}}".into(),
                sensitive: false,
            }],
            headers: vec![Row {
                enabled: true,
                name: "X-Name".into(),
                value: "{{name}}".into(),
                sensitive: false,
            }],
            auth: Auth::Bearer("{{key}}".into()),
            body: Body::Json(r#"{"name":"{{name}}","enabled":{{enabled}}}"#.into()),
            ..Request::default()
        };
        let result = resolve(request, Protection::default(), &values).unwrap();
        assert!(result.sensitive);
        assert_eq!(
            result.request.url,
            "https://fixture.test/v1/x%2Fy%3Fz%26?name=h%C3%A0%20%22n%E1%BB%99i"
        );
        assert_eq!(result.request.headers[0].value, "hà \"nội");
        assert!(matches!(result.request.auth, Auth::Bearer(value) if value == "fixture-auth"));
        let Body::Json(body) = result.request.body else {
            panic!("missing fixture JSON");
        };
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["enabled"], true);
        assert_eq!(json["name"], "hà \"nội");
    }

    #[test]
    fn missing_values_nested_expressions_and_unsafe_authorities_stop_preparation() {
        let request = Request {
            url: "https://{{host}}/".into(),
            ..Request::default()
        };
        let protection = Protection::default();
        assert!(
            matches!(resolve(request.clone(), protection, &Values::new()), Err(Error::Missing(name)) if name == "host")
        );
        assert!(matches!(
            resolve(
                request.clone(),
                protection,
                &Values::from([("host".into(), value("{{other}}", false))])
            ),
            Err(Error::Nested(_))
        ));
        assert!(matches!(
            resolve(
                request,
                protection,
                &Values::from([("host".into(), value("fixture.test@another.test", false))])
            ),
            Err(Error::UrlValue)
        ));
        assert!(plain_http_outside_loopback("http://fixture.test/path"));
        assert!(!plain_http_outside_loopback("http://[::1]:82/path"));
        assert!(!plain_http_outside_loopback("http://127.0.0.1/path"));
        assert!(!plain_http_outside_loopback("https://fixture.test/path"));
    }
}
