use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::body::{Body, PartValue};
use crate::http::{Auth, Request, Row, Verb};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Protection {
    pub url: bool,
    pub body: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Template {
    verb: Verb,
    url: Option<String>,
    params: Vec<Row>,
    headers: Vec<Row>,
    body: StoredBody,
    auth: StoredAuth,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    auth_bindings: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredBody {
    Public(Body),
    Protected(BodyKind),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BodyKind {
    Json,
    Text,
    Form,
    Multipart,
    Binary,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredAuth {
    None,
    Bearer,
    Basic,
    ApiHeader(String),
    ApiQuery(String),
}

impl Template {
    pub fn review(request: &Request, protection: Protection) -> Self {
        let url = (!protection.url && !sensitive_url(&request.url)).then(|| request.url.clone());
        let params = clean_rows(&request.params);
        let headers = clean_rows(&request.headers);
        let body = if protection.body {
            match request.body {
                Body::None => StoredBody::Public(Body::None),
                Body::Json(_) => StoredBody::Protected(BodyKind::Json),
                Body::Text(_) => StoredBody::Protected(BodyKind::Text),
                Body::Form(_) => StoredBody::Protected(BodyKind::Form),
                Body::Multipart(_) => StoredBody::Protected(BodyKind::Multipart),
                Body::Binary(_) => StoredBody::Protected(BodyKind::Binary),
            }
        } else {
            StoredBody::Public(match &request.body {
                Body::Form(rows) => Body::Form(clean_rows(rows)),
                body => body.clone(),
            })
        };
        let auth = match &request.auth {
            Auth::None => StoredAuth::None,
            Auth::Bearer(_) => StoredAuth::Bearer,
            Auth::Basic { .. } => StoredAuth::Basic,
            Auth::ApiHeader { name, .. } => StoredAuth::ApiHeader(name.clone()),
            Auth::ApiQuery { name, .. } => StoredAuth::ApiQuery(name.clone()),
        };
        let auth_bindings = auth_values(&request.auth)
            .into_iter()
            .filter(|(_, value)| is_binding(value))
            .map(|(slot, value)| (slot.into(), value.clone()))
            .collect();
        Self {
            verb: request.verb,
            url,
            params,
            headers,
            body,
            auth,
            auth_bindings,
        }
    }

    pub fn restore(self) -> (Request, Protection) {
        let protection = Protection {
            url: self.url.is_none(),
            body: matches!(self.body, StoredBody::Protected(_)),
        };
        let body = match self.body {
            StoredBody::Public(body) => body,
            StoredBody::Protected(kind) => match kind {
                BodyKind::Json => Body::Json(String::new()),
                BodyKind::Text => Body::Text(String::new()),
                BodyKind::Form => Body::Form(Vec::new()),
                BodyKind::Multipart => Body::Multipart(Vec::new()),
                BodyKind::Binary => Body::Binary(Default::default()),
            },
        };
        let mut auth = match self.auth {
            StoredAuth::None => Auth::None,
            StoredAuth::Bearer => Auth::Bearer(String::new()),
            StoredAuth::Basic => Auth::Basic {
                username: String::new(),
                password: String::new(),
            },
            StoredAuth::ApiHeader(name) => Auth::ApiHeader {
                name,
                value: String::new(),
            },
            StoredAuth::ApiQuery(name) => Auth::ApiQuery {
                name,
                value: String::new(),
            },
        };
        for (slot, value) in auth_values_mut(&mut auth) {
            if let Some(binding) = self
                .auth_bindings
                .get(slot)
                .filter(|binding| is_binding(binding))
            {
                value.clone_from(binding);
            }
        }
        (
            Request {
                verb: self.verb,
                url: self.url.unwrap_or_default(),
                params: self.params,
                headers: self.headers,
                body,
                auth,
            },
            protection,
        )
    }

    pub fn reconcile(self) -> Self {
        let (request, protection) = self.restore();
        Self::review(&request, protection)
    }

    pub fn portable(mut self) -> Self {
        match &mut self.body {
            StoredBody::Public(Body::Binary(path)) => path.clear(),
            StoredBody::Public(Body::Multipart(fields)) => {
                for field in fields {
                    if let PartValue::File(path) = &mut field.value {
                        path.clear();
                    }
                }
            }
            _ => {}
        }
        self
    }

    pub fn method(&self) -> Verb {
        self.verb
    }
}

fn clean_rows(rows: &[Row]) -> Vec<Row> {
    rows.iter()
        .cloned()
        .map(|mut row| {
            if row.sensitive || sensitive_name(&row.name) {
                if !is_binding(&row.value) {
                    row.value.clear();
                }
                row.sensitive = true;
            }
            row
        })
        .collect()
}

fn is_binding(value: &str) -> bool {
    value
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .is_some_and(crate::environment::valid_name)
}

fn auth_values(auth: &Auth) -> Vec<(&'static str, &String)> {
    match auth {
        Auth::None => vec![],
        Auth::Bearer(token) => vec![("auth:token", token)],
        Auth::Basic { username, password } => {
            vec![("auth:user", username), ("auth:password", password)]
        }
        Auth::ApiHeader { value, .. } | Auth::ApiQuery { value, .. } => vec![("auth:key", value)],
    }
}

fn auth_values_mut(auth: &mut Auth) -> Vec<(&'static str, &mut String)> {
    match auth {
        Auth::None => vec![],
        Auth::Bearer(token) => vec![("auth:token", token)],
        Auth::Basic { username, password } => {
            vec![("auth:user", username), ("auth:password", password)]
        }
        Auth::ApiHeader { value, .. } | Auth::ApiQuery { value, .. } => vec![("auth:key", value)],
    }
}

pub fn secret_bundle(
    request: &Request,
    protection: Protection,
) -> serde_json::Result<Option<String>> {
    let mut fields = BTreeMap::<String, String>::new();
    if (protection.url || sensitive_url(&request.url)) && !request.url.is_empty() {
        fields.insert("url".into(), request.url.clone());
    }
    if protection.body && request.body != Body::None {
        fields.insert("body".into(), serde_json::to_string(&request.body)?);
    }
    let form = match &request.body {
        Body::Form(rows) if !protection.body => rows.as_slice(),
        _ => &[],
    };
    for (scope, rows) in [
        ("params", request.params.as_slice()),
        ("headers", request.headers.as_slice()),
        ("form", form),
    ] {
        for (index, row) in rows.iter().enumerate() {
            if (row.sensitive || sensitive_name(&row.name))
                && !row.value.is_empty()
                && !is_binding(&row.value)
            {
                fields.insert(format!("{scope}:{index}"), row.value.clone());
            }
        }
    }
    for (slot, value) in auth_values(&request.auth) {
        if !value.is_empty() && !is_binding(value) {
            fields.insert(slot.into(), value.clone());
        }
    }
    if fields.is_empty() {
        Ok(None)
    } else {
        serde_json::to_string(&fields).map(Some)
    }
}

pub fn hydrate(
    request: &mut Request,
    protection: Protection,
    stored: &str,
) -> serde_json::Result<()> {
    let mut fields: BTreeMap<String, String> = serde_json::from_str(stored)?;
    if protection.url
        && let Some(url) = fields.remove("url")
    {
        request.url = url;
    }
    if protection.body
        && let Some(body) = fields.remove("body")
    {
        request.body = serde_json::from_str(&body)?;
    }
    let form = match &mut request.body {
        Body::Form(rows) if !protection.body => rows.as_mut_slice(),
        _ => &mut [],
    };
    for (scope, rows) in [
        ("params", request.params.as_mut_slice()),
        ("headers", request.headers.as_mut_slice()),
        ("form", form),
    ] {
        for (index, row) in rows.iter_mut().enumerate() {
            if row.sensitive
                && row.value.is_empty()
                && let Some(value) = fields.remove(&format!("{scope}:{index}"))
            {
                row.value = value;
            }
        }
    }
    for (slot, value) in auth_values_mut(&mut request.auth) {
        if value.is_empty()
            && let Some(secret) = fields.remove(slot)
        {
            *value = secret;
        }
    }
    Ok(())
}

pub fn sensitive_name(name: &str) -> bool {
    let name = name.trim();
    [
        "authorization",
        "proxy-authorization",
        "cookie",
        "set-cookie",
        "x-api-key",
        "x-auth-token",
        "api_key",
        "apikey",
        "access_token",
        "refresh_token",
        "client_secret",
        "token",
        "secret",
        "password",
    ]
    .iter()
    .any(|key| name.eq_ignore_ascii_case(key))
}

pub fn sensitive_url(input: &str) -> bool {
    let input = input.split('#').next().unwrap_or_default();
    let authority = input.split_once("://").map_or(input, |(_, rest)| rest);
    if authority
        .split(['/', '?'])
        .next()
        .is_some_and(|host| host.contains('@'))
    {
        return true;
    }
    input.split_once('?').is_some_and(|(_, query)| {
        let base = format!("http://localhost/?{query}");
        reqwest::Url::parse(&base)
            .is_ok_and(|url| url.query_pairs().any(|(key, _)| sensitive_name(&key)))
    })
}

impl Protection {
    pub fn missing(self, request: &Request) -> bool {
        let rows = |rows: &[Row]| {
            rows.iter()
                .any(|row| row.enabled && row.sensitive && row.value.is_empty())
        };
        (self.url && request.url.trim().is_empty())
            || rows(&request.params)
            || rows(&request.headers)
            || match &request.body {
                Body::None => false,
                Body::Json(text) | Body::Text(text) => self.body && text.is_empty(),
                Body::Form(fields) => (self.body && fields.is_empty()) || rows(fields),
                Body::Multipart(fields) => self.body && fields.is_empty(),
                Body::Binary(path) => self.body && path.as_os_str().is_empty(),
            }
    }
}
