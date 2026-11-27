use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui;
use pulse_http::download::DownloadTarget;
use pulse_http::http::{Client, Error, Options, Request, Response};
use tokio::sync::{mpsc as async_channel, oneshot};

use crate::viewer::{Viewer, ViewerLimits};

pub struct SendRequest {
    pub tab_id: u64,
    pub run_id: u64,
    pub request: Request,
    pub options: Options,
    pub connect_timeout: Duration,
    pub download: Option<DownloadTarget>,
    pub viewer_limits: ViewerLimits,
    pub public_origin: Option<String>,
    pub saved_request_id: Option<i64>,
}

pub struct Finished {
    pub tab_id: u64,
    pub run_id: u64,
    pub result: Result<Completed, Error>,
}

pub struct Completed {
    pub response: Arc<Response>,
    pub viewer: Arc<Viewer>,
}

struct Job {
    input: SendRequest,
    cancel: oneshot::Receiver<()>,
}

pub struct Runner {
    jobs: async_channel::Sender<Job>,
    pub events: Receiver<Finished>,
}

impl Runner {
    pub fn new(context: egui::Context) -> std::io::Result<Self> {
        let (jobs, mut inbox) = async_channel::channel::<Job>(1);
        let (outbox, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("pulse-http-network".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    context.request_repaint();
                    return;
                };
                runtime.block_on(async move {
                    let mut client: Option<(Duration, Client)> = None;
                    while let Some(Job { input, cancel }) = inbox.recv().await {
                        let result = async {
                            if client
                                .as_ref()
                                .is_none_or(|(timeout, _)| *timeout != input.connect_timeout)
                            {
                                let configured = Client::new(input.connect_timeout)?;
                                client = Some((input.connect_timeout, configured));
                            }
                            let (_, client) = client.as_ref().ok_or(Error::Client)?;
                            let response = client
                                .execute_with_download(
                                    input.request,
                                    input.options,
                                    cancel,
                                    input.download,
                                )
                                .await?;
                            let viewer = Arc::new(Viewer::new(&response, input.viewer_limits));
                            Ok(Completed {
                                response: Arc::new(response),
                                viewer,
                            })
                        }
                        .await;
                        crate::diagnostics::request(
                            result
                                .as_ref()
                                .map(|completed| completed.response.as_ref())
                                .map_err(|error| *error),
                        );
                        if outbox
                            .send(Finished {
                                tab_id: input.tab_id,
                                run_id: input.run_id,
                                result,
                            })
                            .is_err()
                        {
                            break;
                        }
                        context.request_repaint();
                    }
                });
            })?;
        Ok(Self { jobs, events })
    }

    pub fn send(&self, input: SendRequest) -> Result<oneshot::Sender<()>, Error> {
        let (cancel, receive) = oneshot::channel();
        self.jobs
            .try_send(Job {
                input,
                cancel: receive,
            })
            .map_err(|_| Error::Client)?;
        Ok(cancel)
    }
}
