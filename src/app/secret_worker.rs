use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};

use eframe::egui;
use pulse_http::secrets::Vault;

type Task = Box<dyn FnOnce(&mut Vault) + Send>;

pub(super) struct SecretWorker {
    queue: SyncSender<Task>,
    context: egui::Context,
}

impl SecretWorker {
    pub(super) fn start(context: &egui::Context) -> Option<Self> {
        let (queue, inbox) = sync_channel::<Task>(16);
        std::thread::Builder::new()
            .name("pulse-http-keyring".into())
            .spawn(move || {
                let mut vault = Vault::default();
                while let Ok(task) = inbox.recv() {
                    task(&mut vault);
                }
            })
            .ok()?;
        Some(Self {
            queue,
            context: context.clone(),
        })
    }

    pub(super) fn call<T: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Vault) -> T + Send + 'static,
    ) -> Option<Receiver<T>> {
        let (send, receive) = channel();
        let context = self.context.clone();
        self.queue
            .try_send(Box::new(move |vault| {
                let result = task(vault);
                let _ = send.send(result);
                context.request_repaint();
            }))
            .ok()?;
        Some(receive)
    }

    pub(super) fn discard(&self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let _ = self.queue.try_send(Box::new(move |vault| {
            for id in ids {
                vault.remove(&id);
            }
        }));
    }
}
