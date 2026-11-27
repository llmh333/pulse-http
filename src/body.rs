use std::path::{Path, PathBuf};

use reqwest::RequestBuilder;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::multipart::{Form, Part};
use rustix::fs::OFlags;
use tokio::fs::File;

use crate::http::{Error, Row};

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Body {
    #[default]
    None,
    Json(String),
    Text(String),
    Form(Vec<Row>),
    Multipart(Vec<MultipartField>),
    Binary(PathBuf),
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MultipartField {
    pub enabled: bool,
    pub name: String,
    pub value: PartValue,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartValue {
    Text(String),
    File(PathBuf),
}

impl Body {
    pub(crate) async fn apply(
        self,
        builder: RequestBuilder,
        has_content_type: bool,
    ) -> Result<RequestBuilder, Error> {
        let with_type = |builder: RequestBuilder, mime: &'static str| {
            if has_content_type {
                builder
            } else {
                builder.header(CONTENT_TYPE, mime)
            }
        };
        let builder = match self {
            Self::None => builder,
            Self::Text(text) => with_type(builder, "text/plain; charset=utf-8").body(text),
            Self::Json(json) => {
                if serde_json::from_str::<serde_json::Value>(&json).is_err() {
                    return Err(Error::InvalidJson);
                }
                with_type(builder, "application/json").body(json)
            }
            Self::Form(fields) => {
                let form = fields
                    .into_iter()
                    .filter(|row| row.enabled)
                    .map(|row| (row.name, row.value))
                    .collect::<Vec<_>>();
                if form.iter().any(|(name, _)| name.is_empty()) {
                    return Err(Error::InvalidFormName);
                }
                builder.form(&form)
            }
            Self::Multipart(fields) => {
                if has_content_type {
                    return Err(Error::MultipartContentType);
                }
                let mut form = Form::new();
                for field in fields.into_iter().filter(|field| field.enabled) {
                    if field.name.is_empty() || field.name.contains(['\r', '\n', '\0']) {
                        return Err(Error::InvalidFormName);
                    }
                    let part = match field.value {
                        PartValue::Text(text) => Part::text(text),
                        PartValue::File(path) => {
                            let (file, length) = open_upload_file(&path).await?;
                            let name = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .ok_or(Error::UploadFile)?;
                            Part::stream_with_length(file, length)
                                .file_name(name)
                                .mime_str("application/octet-stream")
                                .map_err(|_| Error::UploadFile)?
                        }
                    };
                    form = form.part(field.name, part);
                }
                builder.multipart(form)
            }
            Self::Binary(path) => {
                let (file, length) = open_upload_file(&path).await?;
                with_type(builder, "application/octet-stream")
                    .header(CONTENT_LENGTH, length)
                    .body(file)
            }
        };
        Ok(builder)
    }
}

async fn open_upload_file(path: &Path) -> Result<(File, u64), Error> {
    if !tokio::fs::metadata(path)
        .await
        .map_err(|_| Error::UploadFile)?
        .is_file()
    {
        return Err(Error::UploadFile);
    }
    let file = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
        .await
        .map_err(|_| Error::UploadFile)?;
    let metadata = file.metadata().await.map_err(|_| Error::UploadFile)?;
    if !metadata.is_file() {
        return Err(Error::UploadFile);
    }
    Ok((file, metadata.len()))
}
