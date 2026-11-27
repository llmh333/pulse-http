use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, Url};
use thiserror::Error;
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use crate::body::Body;
use crate::download::{Download, DownloadTarget};

const MAX_REDIRECTS: usize = 5;
pub const MAX_RESPONSE_RAM: usize = 10 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verb {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Verb {
    pub const ALL: [Self; 7] = [
        Self::Get,
        Self::Post,
        Self::Put,
        Self::Patch,
        Self::Delete,
        Self::Head,
        Self::Options,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
        }
    }

    const fn method(self) -> Method {
        match self {
            Self::Get => Method::GET,
            Self::Post => Method::POST,
            Self::Put => Method::PUT,
            Self::Patch => Method::PATCH,
            Self::Delete => Method::DELETE,
            Self::Head => Method::HEAD,
            Self::Options => Method::OPTIONS,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Row {
    pub enabled: bool,
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub sensitive: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub enum Auth {
    #[default]
    None,
    Bearer(String),
    Basic {
        username: String,
        password: String,
    },
    ApiHeader {
        name: String,
        value: String,
    },
    ApiQuery {
        name: String,
        value: String,
    },
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub verb: Verb,
    pub url: String,
    pub params: Vec<Row>,
    pub headers: Vec<Row>,
    pub body: Body,
    pub auth: Auth,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub timeout: Duration,
    pub same_origin_redirects: bool,
    pub retained_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            same_origin_redirects: false,
            retained_bytes: MAX_RESPONSE_RAM,
        }
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub received_bytes: u64,
    pub elapsed: Duration,
    pub interruption: Option<Error>,
    pub redirect_stopped: Option<&'static str>,
    pub downloaded: Option<PathBuf>,
}

impl Response {
    pub fn truncated(&self) -> bool {
        self.received_bytes > self.body.len() as u64
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Enter a valid HTTP or HTTPS URL.")]
    InvalidUrl,
    #[error("Use the Auth tab for credentials.")]
    UrlCredentials,
    #[error("Query parameter {0} needs a name.")]
    MissingQueryName(usize),
    #[error("Header {0} has an invalid name or value.")]
    InvalidHeader(usize),
    #[error("Header {0} is controlled by the HTTP client.")]
    ReservedHeader(usize),
    #[error("Enter valid authentication details.")]
    InvalidAuth,
    #[error("Authentication conflicts with an existing query parameter or header.")]
    AuthConflict,
    #[error("The request body is not valid JSON.")]
    InvalidJson,
    #[error("Enabled form fields need valid names.")]
    InvalidFormName,
    #[error("Remove the custom Content-Type header so multipart can set its boundary.")]
    MultipartContentType,
    #[error("The selected upload file could not be opened as a regular file.")]
    UploadFile,
    #[error("The download destination already exists. Choose a different filename.")]
    DownloadExists,
    #[error("The response exceeded the configured download limit.")]
    DownloadLimit,
    #[error("The download could not be written. Check the destination and free space.")]
    DownloadWrite,
    #[error("The file was saved, but the filesystem could not confirm it was flushed.")]
    DownloadSync,
    #[error("The request was cancelled.")]
    Cancelled,
    #[error("The request timed out.")]
    Timeout,
    #[error("The destination could not be reached.")]
    Connect,
    #[error("TLS verification or negotiation failed.")]
    Tls,
    #[error("The response ended before it could be read completely.")]
    ResponseRead,
    #[error("The HTTP request failed.")]
    Transport,
    #[error("The HTTP client could not start.")]
    Client,
}

pub struct Client(reqwest::Client);

impl Client {
    pub fn new(connect_timeout: Duration) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .referer(false)
            .connect_timeout(connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| Error::Client)?;
        Ok(Self(client))
    }

    pub async fn execute(
        &self,
        input: Request,
        options: Options,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Response, Error> {
        self.execute_with_download(input, options, cancel, None)
            .await
    }

    pub async fn execute_with_download(
        &self,
        input: Request,
        options: Options,
        mut cancel: oneshot::Receiver<()>,
        target: Option<DownloadTarget>,
    ) -> Result<Response, Error> {
        let started = Instant::now();
        let deadline = started + options.timeout;
        let mut request = wait_for(&mut cancel, deadline, self.build(input)).await??;
        let mut download = if let Some(target) = target {
            Some(wait_for(&mut cancel, deadline, Download::open(target)).await??)
        } else {
            None
        };
        let origin = request.url().origin();
        let safe_to_redirect = options.same_origin_redirects
            && matches!(*request.method(), Method::GET | Method::HEAD)
            && request.body().is_none();
        let mut hops = 0;

        let (mut response, redirect_stopped) = loop {
            let next_request = safe_to_redirect.then(|| request.try_clone()).flatten();
            let response = wait_for(&mut cancel, deadline, self.0.execute(request))
                .await?
                .map_err(transport_error)?;
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308)
                || next_request.is_none()
            {
                break (response, None);
            }
            let next_url = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| response.url().join(value).ok());
            match (next_request, next_url) {
                (Some(mut next), Some(url))
                    if url.origin() == origin
                        && url.username().is_empty()
                        && url.password().is_none()
                        && hops < MAX_REDIRECTS =>
                {
                    *next.url_mut() = url;
                    request = next;
                    hops += 1;
                }
                (_, Some(url)) if url.origin() != origin => {
                    break (response, Some("Redirect stopped at a different origin."));
                }
                _ => {
                    break (
                        response,
                        Some("Invalid redirect or redirect limit reached."),
                    );
                }
            }
        };

        let status = response.status();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        let mut body = Vec::new();
        let capture_limit = options.retained_bytes.min(MAX_RESPONSE_RAM);
        let mut received_bytes = 0_u64;
        let mut interruption = loop {
            match wait_for(&mut cancel, deadline, response.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    received_bytes = received_bytes.saturating_add(chunk.len() as u64);
                    let keep = chunk.len().min(capture_limit - body.len());
                    let needed = body.len() + keep;
                    if needed > body.capacity() {
                        let reserve = (body.capacity() * 2).max(needed).min(capture_limit);
                        body.reserve_exact(reserve - body.len());
                    }
                    body.extend_from_slice(&chunk[..keep]);
                    if let Some(download) = &mut download
                        && let Err(error) = wait_for(&mut cancel, deadline, download.append(&chunk))
                            .await
                            .and_then(|result| result)
                    {
                        break Some(error);
                    }
                }
                Ok(Ok(None)) => break None,
                Ok(Err(error)) if error.is_timeout() => break Some(Error::Timeout),
                Ok(Err(_)) => break Some(Error::ResponseRead),
                Err(error) => break Some(error),
            }
        };
        let mut downloaded = None;
        if interruption.is_none()
            && let Some(mut download) = download
        {
            let completed = wait_for(&mut cancel, deadline, download.sync())
                .await
                .and_then(|result| result)
                .and_then(|()| download.publish());
            match completed {
                Ok(path) => downloaded = Some(path),
                Err(error) => interruption = Some(error),
            }
        }
        Ok(Response {
            status: status.as_u16(),
            headers,
            body,
            received_bytes,
            elapsed: started.elapsed(),
            interruption,
            redirect_stopped,
            downloaded,
        })
    }

    async fn build(&self, input: Request) -> Result<reqwest::Request, Error> {
        let mut url = Url::parse(input.url.trim()).map_err(|_| Error::InvalidUrl)?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(Error::InvalidUrl);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::UrlCredentials);
        }
        url.set_fragment(None);
        for (index, row) in input
            .params
            .into_iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
        {
            if row.name.is_empty() {
                return Err(Error::MissingQueryName(index + 1));
            }
            url.query_pairs_mut().append_pair(&row.name, &row.value);
        }
        let mut headers = HeaderMap::new();
        for (index, row) in input
            .headers
            .into_iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
        {
            let name = HeaderName::from_bytes(row.name.as_bytes())
                .map_err(|_| Error::InvalidHeader(index + 1))?;
            if reserved_header(&name) {
                return Err(Error::ReservedHeader(index + 1));
            }
            let mut value =
                HeaderValue::from_str(&row.value).map_err(|_| Error::InvalidHeader(index + 1))?;
            if matches!(name.as_str(), "authorization" | "cookie" | "x-api-key") {
                value.set_sensitive(true);
            }
            headers.append(name, value);
        }
        match &input.auth {
            Auth::ApiQuery { name, value } if !name.is_empty() && !value.is_empty() => {
                if url.query_pairs().any(|(key, _)| key == name.as_str()) {
                    return Err(Error::AuthConflict);
                }
                url.query_pairs_mut().append_pair(name, value);
            }
            Auth::ApiHeader { name, value } if !value.is_empty() => {
                let name =
                    HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::InvalidAuth)?;
                if reserved_header(&name) {
                    return Err(Error::InvalidAuth);
                }
                if headers.contains_key(&name) {
                    return Err(Error::AuthConflict);
                }
                let mut value = HeaderValue::from_str(value).map_err(|_| Error::InvalidAuth)?;
                value.set_sensitive(true);
                headers.insert(name, value);
            }
            Auth::ApiHeader { .. } | Auth::ApiQuery { .. } => return Err(Error::InvalidAuth),
            Auth::Basic { .. } | Auth::Bearer(_) if headers.contains_key(AUTHORIZATION) => {
                return Err(Error::AuthConflict);
            }
            _ => {}
        }
        let has_content_type = headers.contains_key(CONTENT_TYPE);
        let builder = self.0.request(input.verb.method(), url).headers(headers);
        let builder = match input.auth {
            Auth::Bearer(token) if !token.is_empty() => builder.bearer_auth(token),
            Auth::Basic { username, password }
                if !username.is_empty() && !username.contains(':') =>
            {
                builder.basic_auth(username, Some(password))
            }
            Auth::Bearer(_) | Auth::Basic { .. } => return Err(Error::InvalidAuth),
            _ => builder,
        };
        let builder = input.body.apply(builder, has_content_type).await?;
        builder.build().map_err(|_| Error::InvalidAuth)
    }
}

pub(crate) fn reserved_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "upgrade"
            | "proxy-authorization"
    )
}

fn transport_error(error: reqwest::Error) -> Error {
    use std::error::Error as _;

    if error.is_timeout() {
        return Error::Timeout;
    }
    let mut source = error.source();
    while let Some(current) = source {
        if current.is::<rustls::Error>() {
            return Error::Tls;
        }
        source = current
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .map(|inner| inner as &(dyn std::error::Error + 'static))
            .or_else(|| current.source());
    }
    if error.is_connect() {
        Error::Connect
    } else {
        Error::Transport
    }
}

async fn wait_for<T>(
    cancel: &mut oneshot::Receiver<()>,
    deadline: Instant,
    future: impl Future<Output = T>,
) -> Result<T, Error> {
    tokio::select! {
        biased;
        _ = cancel => Err(Error::Cancelled),
        result = timeout_at(deadline, future) => result.map_err(|_| Error::Timeout),
    }
}
