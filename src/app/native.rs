// SPDX-License-Identifier: GPL-3.0-only
//! A1: optional view-only commands for a dedicated Files instance in the AI sandbox.
use super::{App, Application, Message, SinkExt, Subscription, Tab, Task};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    sync::mpsc,
};
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    action: String,
    #[serde(default)]
    view: String,
    #[serde(default)]
    names: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct Call {
    request: Request,
    instance: std::sync::Arc<str>,
    reply: mpsc::Sender<Value>,
}
const ROOT: &str = "/work";
pub(super) fn subscription() -> Subscription<Message> {
    Subscription::run_with("baimo-files-v1", |_| {
        cosmic::iced::stream::channel(
            4,
            |mut tx: cosmic::iced::futures::channel::mpsc::Sender<Message>| async move {
                let Ok(epoch) = std::fs::read_to_string("/proc/sys/kernel/random/uuid") else {
                    return;
                };
                let instance: std::sync::Arc<str> = epoch.trim().into();
                let Ok(listener) = UnixListener::bind("/control/files.sock") else {
                    return;
                };
                while let Ok((socket, _)) = listener.accept().await {
                    let request = async {
                        let mut reader = BufReader::new(socket);
                        let mut bytes = Vec::new();
                        (&mut reader)
                            .take(8193)
                            .read_until(b'\n', &mut bytes)
                            .await
                            .ok()?;
                        let result = match serde_json::from_slice::<Request>(&bytes) {
                            Ok(request)
                                if request.version == 1
                                    && bytes.len() <= 8192
                                    && bytes.last() == Some(&b'\n') =>
                            {
                                let (reply, mut rx) = mpsc::channel(1);
                                tx.send(Message::Native(Call {
                                    request,
                                    instance: instance.clone(),
                                    reply,
                                }))
                                .await
                                .ok()?;
                                rx.recv().await?
                            }
                            _ => json!({"error":"invalid_request"}),
                        };
                        let mut data = serde_json::to_vec(&result).ok()?;
                        data.push(b'\n');
                        reader.get_mut().write_all(&data).await.ok()
                    };
                    let _ = tokio::time::timeout(Duration::from_secs(3), request).await;
                }
            },
        )
    })
}
impl App {
    pub(super) fn native(&mut self, call: Call) -> Task<Message> {
        let req = &call.request;
        let mut views = Vec::new();
        let mut target = None;
        let mut task = Task::none();
        for entity in self.tab_model.iter() {
            let Some(tab) = self.tab_model.data::<Tab>(entity) else {
                continue;
            };
            let Some(dir) = tab.location.path_opt() else {
                continue;
            };
            let Ok(path) = dir.strip_prefix(ROOT) else {
                continue;
            };
            if !dir.canonicalize().is_ok_and(|p| p.starts_with(ROOT)) {
                continue;
            }
            let key = format!("{}:{entity:?}:{}", call.instance, path.display());
            let mut items: Vec<String> = tab
                .items_opt()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let p = item.path_opt()?;
                    if p.parent() != Some(dir) {
                        return None;
                    }
                    Some(p.file_name()?.to_str()?.to_owned())
                })
                .take(128)
                .collect();
            items.sort();
            let selected: Vec<_> = self
                .selected_paths(Some(entity))
                .filter_map(|p| p.file_name()?.to_str().map(str::to_owned))
                .collect();
            views.push(json!({"view":key,"directory":path,"active":self.tab_model.active()==entity,"items":items,"selected":selected,"ready":tab.items_opt().is_some()}));
            if key == req.view {
                target = Some((entity, dir.to_path_buf(), items));
            }
        }
        let result = if req.action == "observe" {
            json!({"version":1,"app":"cosmic-files","views":views})
        } else if let Some((e, dir, items)) = target {
            match req.action.as_str() {
                "activate" => {
                    task = self.update(Message::TabActivate(e));
                    json!({"ok":true})
                }
                "select"
                    if req.names.len() <= 32
                        && req.names.iter().all(|n| {
                            items.contains(n) && Path::new(n).file_name() == Some(n.as_ref())
                        }) =>
                {
                    self.tab_model
                        .data_mut::<Tab>(e)
                        .unwrap()
                        .select_paths(req.names.iter().map(|n| dir.join(n)).collect());
                    json!({"ok":true})
                }
                _ => json!({"error":"invalid_action_or_item"}),
            }
        } else {
            json!({"error":"stale_view"})
        };
        let _ = call.reply.try_send(result);
        task
    }
}
