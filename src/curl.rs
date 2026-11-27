use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use reqwest::header::{HeaderName, HeaderValue};
use serde_json::Value;
use thiserror::Error;
use url::{Url, form_urlencoded};

use crate::body::{Body, MultipartField, PartValue};
use crate::http::{Auth, Request, Row, Verb, reserved_header};
use crate::template::{Protection, sensitive_name, sensitive_url};

pub const MAX_COMMAND_BYTES: usize = 128 * 1024;
const REDACTED: &str = "REDACTED";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Paste a single command starting with curl.")]
    Command,
    #[error(
        "Use literal arguments with balanced quotes. Shell operators and expansions are unsupported."
    )]
    Shell,
    #[error("The command exceeds the 128 KiB limit.")]
    TooLong,
    #[error("Use exactly one HTTP or HTTPS URL without embedded credentials.")]
    Url,
    #[error("Option {0} is unsupported.")]
    Unsupported(String),
    #[error("An option has a missing, invalid, or conflicting argument.")]
    OptionValue,
    #[error("A header is invalid or cannot be set in Pulse HTTP.")]
    Header,
    #[error("The command uses unsupported or conflicting body options.")]
    Body,
    #[error("Select a file with a UTF-8 path to include it in a command.")]
    FilePath,
}

pub struct Imported {
    pub request: Request,
    pub protection: Protection,
    pub select_files: bool,
}

fn words(input: &str) -> Result<impl Iterator<Item = String>, Error> {
    if input.len() > MAX_COMMAND_BYTES {
        return Err(Error::TooLong);
    }
    if unsafe_control(input) {
        return Err(Error::Shell);
    }
    let input = input.trim();
    let mut quote = None;
    let mut literal = String::with_capacity(input.len());
    let mut start = 0;
    let mut bytes = input.bytes().enumerate();
    while let Some((index, byte)) = bytes.next() {
        match (quote, byte) {
            (Some(b'\''), b'\'') | (Some(b'"'), b'"') => quote = None,
            (Some(b'\''), _) => {}
            (_, b'\\') => {
                if bytes.next().ok_or(Error::Shell)?.1 == b'\n' {
                    literal.push_str(&input[start..index]);
                    start = index + 2;
                }
            }
            (None, b'\'' | b'"') => quote = Some(byte),
            (_, b'$' | 0x60)
            | (
                None,
                b';' | b'|' | b'&' | b'<' | b'>' | b'(' | b')' | b'\n' | b'#' | b'~' | b'{' | b'}'
                | b'*' | b'?' | b'[',
            ) => {
                return Err(Error::Shell);
            }
            _ => {}
        }
    }
    literal.push_str(&input[start..]);
    let mut args = shlex::split(&literal).ok_or(Error::Shell)?.into_iter();
    if args.next().as_deref() != Some("curl") {
        return Err(Error::Command);
    }
    Ok(args)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DataKind {
    Form,
    Json,
}

pub fn import(input: &str) -> Result<Imported, Error> {
    let mut args = words(input)?;
    let mut request = Request::default();
    let mut url = None;
    let mut method = None;
    let mut data: Option<(DataKind, String)> = None;
    let mut multipart = Vec::new();
    let mut binary = false;
    let mut head = false;
    let mut query = false;
    let mut upload = false;
    let mut positional = false;
    while let Some(arg) = args.next() {
        if positional || !arg.starts_with('-') {
            set_once(&mut url, arg)?;
            continue;
        }
        if arg == "--" {
            positional = true;
            continue;
        }
        let (flag, attached) = if arg.starts_with("--") {
            arg.split_once("=")
                .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)))
        } else if arg.starts_with("-sS") && arg.len() == 3 {
            (arg.as_str(), None)
        } else {
            let end = arg
                .char_indices()
                .nth(2)
                .map_or(arg.len(), |(index, _)| index);
            (
                &arg[..end],
                arg.get(end..).filter(|value| !value.is_empty()),
            )
        };
        let mut value = || {
            attached
                .map(str::to_owned)
                .or_else(|| args.next())
                .ok_or(Error::OptionValue)
        };
        match flag {
            "--url" => set_once(&mut url, value()?)?,
            "-X" | "--request" => {
                let value = value()?;
                let verb = Verb::ALL
                    .into_iter()
                    .find(|verb| verb.label() == value)
                    .ok_or(Error::OptionValue)?;
                set_once(&mut method, verb)?;
            }
            "-H" | "--header" => request.headers.push(import_header(&value()?)?),
            "-u" | "--user" => {
                let value = value()?;
                let (username, password) = value.split_once(':').ok_or(Error::OptionValue)?;
                if request.auth != Auth::None || username.is_empty() {
                    return Err(Error::OptionValue);
                }
                request.auth = Auth::Basic {
                    username: username.into(),
                    password: password.into(),
                };
            }
            "-I" | "--head" if attached.is_none() => head = true,
            "-G" | "--get" if attached.is_none() => query = true,
            "--compressed" | "-q" | "--disable" | "-g" | "--globoff" | "-s" | "-S" | "-sS"
            | "--silent" | "--show-error"
                if attached.is_none() => {}
            "--noproxy" if value()? == "*" => {}
            "-d" | "--data" | "--data-ascii" | "--data-raw" | "--data-binary"
            | "--data-urlencode" | "--json" => {
                let mut value = value()?;
                if flag == "--data-urlencode" {
                    value = encode_data(&value)?;
                } else if flag != "--data-raw" && value.starts_with('@') {
                    if flag != "--data-binary" || value == "@-" || value.len() == 1 || binary {
                        return Err(Error::Body);
                    }
                    binary = true;
                    continue;
                }
                let kind = if flag == "--json" {
                    DataKind::Json
                } else {
                    DataKind::Form
                };
                match &mut data {
                    Some((previous, text)) if *previous == kind => {
                        if kind == DataKind::Form {
                            text.push('&');
                        }
                        text.push_str(&value);
                    }
                    None => data = Some((kind, value)),
                    _ => return Err(Error::Body),
                }
            }
            "-T" | "--upload-file" => {
                if binary || matches!(value()?.as_str(), "" | "-" | ".") {
                    return Err(Error::Body);
                }
                binary = true;
                upload = true;
            }
            "-F" | "--form" | "--form-string" => {
                let value = value()?;
                let (name, value) = value.split_once('=').ok_or(Error::Body)?;
                if name.is_empty() || name.contains(['\r', '\n', ';', '"', '\\']) {
                    return Err(Error::Body);
                }
                let part = if flag == "--form-string" {
                    PartValue::Text(value.into())
                } else {
                    if value.contains([';', '"', '\\']) || value.starts_with('<') {
                        return Err(Error::Body);
                    }
                    if let Some(path) = value.strip_prefix('@') {
                        if matches!(path, "" | "-") || path.contains(',') {
                            return Err(Error::Body);
                        }
                        PartValue::File(PathBuf::new())
                    } else {
                        PartValue::Text(value.into())
                    }
                };
                multipart.push(MultipartField {
                    enabled: true,
                    name: name.into(),
                    value: part,
                });
            }
            _ => {
                let label = if flag.len() <= 40
                    && flag
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    flag.into()
                } else {
                    "(unrecognized)".into()
                };
                return Err(Error::Unsupported(label));
            }
        }
    }
    let raw_url = url.ok_or(Error::Url)?;
    let mut url = Url::parse(&raw_url).map_err(|_| Error::Url)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || raw_url.contains(['{', '}'])
    {
        return Err(Error::Url);
    }
    url.set_fragment(None);

    if [binary, data.is_some(), !multipart.is_empty()]
        .into_iter()
        .filter(|selected| *selected)
        .count()
        > 1
        || (query && (binary || !multipart.is_empty() || head))
        || (head
            && (data.is_some()
                || binary
                || !multipart.is_empty()
                || method.is_some_and(|method| method != Verb::Head)))
    {
        return Err(Error::Body);
    }
    let has_body = binary || data.is_some() || !multipart.is_empty();
    request.verb = method.unwrap_or(if head {
        Verb::Head
    } else if upload {
        Verb::Put
    } else if has_body && !query {
        Verb::Post
    } else {
        Verb::Get
    });
    let mut protection = Protection::default();
    if let Some((kind, data)) = data {
        if query {
            let mut query = url
                .query()
                .filter(|value| !value.is_empty())
                .map_or_else(String::new, |value| format!("{value}&"));
            query.push_str(&data);
            url.set_query(Some(&query));
        } else {
            if kind == DataKind::Json {
                add_default_header(&mut request.headers, "Accept", "application/json");
            }
            let content_type = request
                .headers
                .iter()
                .find(|row| row.name.eq_ignore_ascii_case("content-type"))
                .map(|row| row.value.as_str());
            let is_json = kind == DataKind::Json || content_type.is_some_and(json_mime);
            if let Some(json) = is_json
                .then(|| serde_json::from_str::<Value>(&data).ok())
                .flatten()
            {
                protection.body = json_has_sensitive_key(&json);
                request.body = Body::Json(data);
            } else {
                if kind == DataKind::Json {
                    return Err(Error::Body);
                }
                let form = content_type.is_none_or(|value| {
                    value.split(';').next() == Some("application/x-www-form-urlencoded")
                });
                add_default_header(
                    &mut request.headers,
                    "Content-Type",
                    "application/x-www-form-urlencoded",
                );
                request.body = if form {
                    let mut encoded = form_urlencoded::Serializer::new(String::new());
                    let rows = form_urlencoded::parse(data.as_bytes())
                        .map(|(name, value)| {
                            let sensitive = sensitive_name(&name);
                            protection.body |= sensitive;
                            encoded.append_pair(&name, &value);
                            Row {
                                enabled: true,
                                name: name.into(),
                                value: value.into(),
                                sensitive,
                            }
                        })
                        .collect::<Vec<_>>();
                    if encoded.finish() == data && rows.iter().all(|row| !row.name.is_empty()) {
                        protection.body = false;
                        Body::Form(rows)
                    } else {
                        Body::Text(data)
                    }
                } else {
                    Body::Text(data)
                };
            }
        }
    } else if binary {
        if !upload {
            add_default_header(
                &mut request.headers,
                "Content-Type",
                "application/x-www-form-urlencoded",
            );
        }
        request.body = Body::Binary(PathBuf::new());
    } else if !multipart.is_empty() {
        if request
            .headers
            .iter()
            .any(|row| row.name.eq_ignore_ascii_case("content-type"))
        {
            return Err(Error::Header);
        }
        protection.body = multipart.iter().any(|field| sensitive_name(&field.name));
        request.body = Body::Multipart(multipart);
    }
    if let [index] = request
        .headers
        .iter()
        .enumerate()
        .filter(|(_, row)| row.name.eq_ignore_ascii_case("authorization"))
        .map(|(index, _)| index)
        .collect::<Vec<_>>()
        .as_slice()
    {
        if request.auth != Auth::None {
            return Err(Error::OptionValue);
        }
        let header = &request.headers[*index].value;
        if let Some((scheme, token)) = header.split_once(' ')
            && scheme.eq_ignore_ascii_case("bearer")
            && !token.is_empty()
            && token.trim() == token
        {
            request.auth = Auth::Bearer(token.into());
            request.headers.remove(*index);
        }
    } else if request.auth != Auth::None
        && request
            .headers
            .iter()
            .any(|row| row.name.eq_ignore_ascii_case("authorization"))
    {
        return Err(Error::OptionValue);
    }
    request.url = url.into();
    protection.url = sensitive_url(&request.url);
    let select_files = binary
        || matches!(&request.body, Body::Multipart(fields) if fields.iter().any(|field| matches!(field.value, PartValue::File(_))));
    Ok(Imported {
        request,
        protection,
        select_files,
    })
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), Error> {
    if slot.is_some() {
        return Err(Error::OptionValue);
    }
    *slot = Some(value);
    Ok(())
}

fn unsafe_control(value: &str) -> bool {
    value
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}

fn encode_data(value: &str) -> Result<String, Error> {
    let (name, content) = if let Some((name, content)) = value.split_once('=') {
        (name, content)
    } else {
        if value.contains('@') {
            return Err(Error::Body);
        }
        ("", value)
    };
    let encoded = form_urlencoded::byte_serialize(content.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    Ok(if name.is_empty() {
        encoded
    } else {
        format!("{name}={encoded}")
    })
}

fn import_header(header: &str) -> Result<Row, Error> {
    // In cURL, "Name:" disables a built-in header; "Name;" sends an empty value.
    let (name, value) = header
        .split_once(':')
        .map(|(name, value)| (name, value.trim_start_matches([' ', '\t'])))
        .filter(|(_, value)| !value.is_empty())
        .or_else(|| header.strip_suffix(';').map(|name| (name, "")))
        .ok_or(Error::Header)?;
    let parsed = HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::Header)?;
    if reserved_header(&parsed) || HeaderValue::from_str(value).is_err() {
        return Err(Error::Header);
    }
    Ok(Row {
        enabled: true,
        name: name.into(),
        value: value.into(),
        sensitive: sensitive_name(name),
    })
}

fn add_default_header(headers: &mut Vec<Row>, name: &str, value: &str) {
    if !headers
        .iter()
        .any(|row| row.name.eq_ignore_ascii_case(name))
    {
        headers.push(Row {
            enabled: true,
            name: name.into(),
            value: value.into(),
            sensitive: false,
        });
    }
}

fn json_mime(value: &str) -> bool {
    let mime = value.split(';').next().unwrap_or_default().trim();
    mime.eq_ignore_ascii_case("application/json") || mime.to_ascii_lowercase().ends_with("+json")
}

fn json_contains_secret(text: &str) -> bool {
    serde_json::from_str(text).is_ok_and(|json| json_has_sensitive_key(&json))
}

fn json_has_sensitive_key(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields
            .iter()
            .any(|(name, value)| sensitive_name(name) || json_has_sensitive_key(value)),
        Value::Array(items) => items.iter().any(json_has_sensitive_key),
        _ => false,
    }
}

pub fn export(request: &Request, protection: Protection, reveal: bool) -> Result<String, Error> {
    let hide = |private: bool| private && !reveal;
    let redact = |value: &str, private: bool| {
        if hide(private) {
            REDACTED.to_owned()
        } else {
            value.to_owned()
        }
    };
    let mut url = if hide(protection.url || sensitive_url(&request.url)) {
        "https://redacted.invalid".into()
    } else {
        request
            .url
            .trim()
            .split('#')
            .next()
            .filter(|url| {
                url.starts_with("https://") || url.starts_with("http://") || url.starts_with("{{")
            })
            .ok_or(Error::Url)?
            .to_owned()
    };
    let mut query = form_urlencoded::Serializer::new(String::new());
    for row in request.params.iter().filter(|row| row.enabled) {
        query.append_pair(
            &row.name,
            &redact(&row.value, row.sensitive || sensitive_name(&row.name)),
        );
    }
    if let Auth::ApiQuery { name, value } = &request.auth {
        query.append_pair(name, &redact(value, true));
    }
    let query = query.finish();
    if !query.is_empty() {
        if !url.ends_with(['?', '&']) {
            url.push(if url.contains('?') { '&' } else { '?' });
        }
        url.push_str(&query);
    }
    let mut command = String::from("curl --disable --globoff --noproxy '*' --compressed");
    let mut option = |flag: &str, argument: &str| {
        if unsafe_control(argument) {
            return Err(Error::Shell);
        }
        let quoted = shlex::try_quote(argument).map_err(|_| Error::Shell)?;
        write!(command, " {flag} {quoted}").map_err(|_| Error::Shell)
    };
    if request.verb == Verb::Head {
        if request.body != Body::None {
            return Err(Error::Body);
        }
        option("--head --request", "HEAD")?;
    } else {
        option("--request", request.verb.label())?;
    }
    let content_type = request
        .headers
        .iter()
        .any(|row| row.enabled && row.name.eq_ignore_ascii_case("content-type"));
    for row in request.headers.iter().filter(|row| row.enabled) {
        let value = redact(&row.value, row.sensitive || sensitive_name(&row.name));
        option("--header", &header_argument(&row.name, &value)?)?;
    }
    match &request.auth {
        Auth::None | Auth::ApiQuery { .. } => {}
        Auth::Basic { username, password } => option(
            "--user",
            &format!("{}:{}", redact(username, true), redact(password, true)),
        )?,
        Auth::Bearer(token) => option(
            "--header",
            &header_argument("Authorization", &format!("Bearer {}", redact(token, true)))?,
        )?,
        Auth::ApiHeader { name, value } => {
            option("--header", &header_argument(name, &redact(value, true))?)?
        }
    }
    match &request.body {
        Body::None => {}
        Body::Json(json) => {
            if !content_type {
                option("--header", "Content-Type: application/json")?;
            }
            let json = if hide(protection.body || json_contains_secret(json)) {
                "\"REDACTED\""
            } else {
                json
            };
            option("--data-raw", json)?;
        }
        Body::Text(raw) => {
            if !content_type {
                option("--header", "Content-Type: text/plain; charset=utf-8")?;
            }
            let form = request.headers.iter().any(|row| {
                row.enabled
                    && row.name.eq_ignore_ascii_case("content-type")
                    && row.value.starts_with("application/x-www-form-urlencoded")
            });
            let private = (form
                && form_urlencoded::parse(raw.as_bytes()).any(|(name, _)| sensitive_name(&name)))
                || json_contains_secret(raw);
            option("--data-raw", &redact(raw, protection.body || private))?;
        }
        Body::Form(rows) => {
            let mut data = form_urlencoded::Serializer::new(String::new());
            for row in rows.iter().filter(|row| row.enabled) {
                data.append_pair(
                    &row.name,
                    &redact(
                        &row.value,
                        protection.body || row.sensitive || sensitive_name(&row.name),
                    ),
                );
            }
            option("--data-raw", &data.finish())?;
        }
        Body::Multipart(fields) => {
            if content_type {
                return Err(Error::Header);
            }
            for field in fields.iter().filter(|field| field.enabled) {
                if field.name.is_empty() || field.name.contains(['=', '\r', '\n', ';', '"', '\\']) {
                    return Err(Error::Body);
                }
                match &field.value {
                    PartValue::Text(value) => option(
                        "--form-string",
                        &format!(
                            "{}={}",
                            field.name,
                            redact(value, protection.body || sensitive_name(&field.name))
                        ),
                    )?,
                    PartValue::File(path) => {
                        let path = upload_path(path, reveal)?;
                        if path.contains([',', ';', '"', '\\', '\r', '\n']) {
                            return Err(Error::FilePath);
                        }
                        option("--form", &format!("{}=@{path}", field.name))?;
                    }
                }
            }
        }
        Body::Binary(path) => {
            if !content_type {
                option("--header", "Content-Type: application/octet-stream")?;
            }
            option("--data-binary", &format!("@{}", upload_path(path, reveal)?))?;
        }
    }
    option("--", &url)?;
    if command.len() > MAX_COMMAND_BYTES {
        return Err(Error::TooLong);
    }
    Ok(command)
}

fn header_argument(name: &str, value: &str) -> Result<String, Error> {
    let parsed = HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::Header)?;
    if reserved_header(&parsed) || HeaderValue::from_str(value).is_err() {
        return Err(Error::Header);
    }
    Ok(if value.is_empty() {
        format!("{name};")
    } else {
        format!("{name}: {value}")
    })
}

fn upload_path(path: &Path, reveal: bool) -> Result<&str, Error> {
    if !reveal || path.as_os_str().is_empty() {
        return Ok("./SELECT_UPLOAD_FILE");
    }
    path.to_str()
        .filter(|path| *path != "-")
        .ok_or(Error::FilePath)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_command_preserves_literal_body_and_enabled_headers() {
        let imported = import(
            "curl 'https://example.test/api?a=1&a=2' \\\n  \
             -H 'X-Test: one' -H 'X-Test: two' -H 'X-Empty;' \
             -H 'Content-Type: application/json' --data-raw '{\"note\":\"$a & b; c\"}'",
        )
        .unwrap();
        assert_eq!(imported.request.verb, Verb::Post);
        assert_eq!(imported.request.url, "https://example.test/api?a=1&a=2");
        assert_eq!(imported.request.headers[2].value, "");
        let exported = export(&imported.request, imported.protection, false).unwrap();
        let round_trip = import(&exported).unwrap();
        assert!(round_trip.request == imported.request);
    }

    #[test]
    fn supports_inline_forms_and_uploads_requiring_new_files() {
        let form = import("curl -d 'name=a+b' -d 'name=c' https://example.test").unwrap();
        let Body::Form(rows) = form.request.body else {
            panic!("expected structured form")
        };
        assert_eq!(
            rows.iter()
                .map(|row| row.value.as_str())
                .collect::<Vec<_>>(),
            ["a b", "c"]
        );
        let query =
            import("curl -G --data-urlencode 'name=a b' 'https://example.test/?name=c'").unwrap();
        assert_eq!(query.request.verb, Verb::Get);
        assert_eq!(query.request.url, "https://example.test/?name=c&name=a%20b");
        let multipart = import("curl -F 'upload=@/some/private/path' --form-string 'text=@literal;test' https://example.test").unwrap();
        assert!(multipart.select_files);
        let Body::Multipart(fields) = multipart.request.body else {
            panic!("expected multipart")
        };
        assert!(matches!(&fields[0].value, PartValue::File(path) if path.as_os_str().is_empty()));
        assert!(matches!(&fields[1].value, PartValue::Text(value) if value == "@literal;test"));
        let binary = import("curl -T /some/private/path -X PATCH https://example.test").unwrap();
        assert!(binary.select_files);
        assert_eq!(binary.request.verb, Verb::Patch);
        assert!(matches!(binary.request.body, Body::Binary(path) if path.as_os_str().is_empty()));
    }

    #[test]
    fn masks_private_fields_and_quotes_apostrophes() {
        let request = import(
            "curl 'https://example.test/?access_token=url-secret' -u 'username:password-secret' \
             -H 'Cookie: cookie-secret' --json '{\"items\":[{\"token\":\"body-secret\"}]}'",
        )
        .unwrap();
        let masked = export(&request.request, request.protection, false).unwrap();
        assert!(masked.contains("redacted.invalid") && masked.contains(REDACTED));
        for value in [
            "url-secret",
            "password-secret",
            "cookie-secret",
            "body-secret",
            "username",
        ] {
            assert!(!masked.contains(value));
        }
        let revealed = export(&request.request, request.protection, true).unwrap();
        let parsed = import(&revealed).unwrap();
        assert!(
            parsed.request.auth == request.request.auth
                && parsed.request.body == request.request.body
        );

        let request = Request {
            verb: Verb::Patch,
            url: "https://example.test/path?a=1".into(),
            auth: Auth::ApiQuery {
                name: "key".into(),
                value: "q' & a".into(),
            },
            params: vec![Row {
                enabled: true,
                name: "a".into(),
                value: "a +".into(),
                sensitive: false,
            }],
            body: Body::Text("I'm a $literal; with \nquotes \" inside".into()),
            ..Request::default()
        };
        let exported = export(&request, Protection::default(), true).unwrap();
        let parsed = import(&exported).unwrap();
        assert_eq!(
            parsed.request.url,
            "https://example.test/path?a=1&a=a+%2B&key=q%27+%26+a"
        );
        assert!(parsed.request.body == request.body);
    }

    #[test]
    fn rejects_shell_syntax_unsafe_options_and_file_indirections() {
        for input in [
            "curl https://example.test; uname",
            "curl https://example.test\ncurl https://a.test",
            "curl https://example.test | cat",
            "curl \"https://example.test/$HOME\"",
            "curl https://example.test -d $(date)",
            "curl https://example.test -F 'part=</dev/null'",
            "curl https://example.test --data @/dev/null",
            "curl https://example.test --data-urlencode field@/dev/null",
            "curl https://example.test --data-binary @-",
            "curl https://example.test -H @/dev/null",
            "curl --config /dev/null https://example.test",
            "curl -k https://example.test",
            "curl -L https://example.test",
            "curl https://example.test https://other.test",
            "curl 'https://user:pass@example.test'",
        ] {
            assert!(import(input).is_err(), "{input}");
        }
        assert!(
            matches!(import("curl --config=private-file https://example.test"), Err(Error::Unsupported(option)) if option == "--config")
        );
        assert!(matches!(
            import("curl https://example.test\x1b"),
            Err(Error::Shell)
        ));
        assert!(matches!(
            import(&"a".repeat(MAX_COMMAND_BYTES + 1)),
            Err(Error::TooLong)
        ));
    }
}
