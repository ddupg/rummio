use super::*;
use crate::strings;
use rummio_core::Source;

impl Workspace {
    pub(super) fn agents_form(&self, editor: &Editor, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let mut body = col().gap(px(10.));
        if let Some(tab) = self.browser.current() {
            let loc = &tab.loc;
            let account = self.browser.account(loc.account);
            body = body
                .child(
                    div()
                        .child(format!("{} · {}", account.name, self.browser.uri(loc)))
                        .font_family("Menlo")
                        .text_size(px(12.))
                        .text_color(p.blue),
                )
                .child(label(strings::AGENT_NAME))
                .child(Input::new(&editor.field))
                .child(
                    row()
                        .id("preview-access")
                        .cursor_pointer()
                        .gap(px(8.))
                        .child(self.checkbox(editor.preview_access))
                        .child(label("Allow file previews and registered tables"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(e) = &mut this.editor {
                                e.preview_access = !e.preview_access;
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.quiet)
                        .child(strings::AGENT_HINT),
                );
        } else {
            body = body.child(div().child(strings::CHOOSE_SCOPE));
        }
        for grant in &self.grants {
            let id = grant.id.clone();
            let label_text = if grant.active {
                format!(
                    "{} · {}",
                    grant.name,
                    if grant.preview {
                        "Preview"
                    } else {
                        "Metadata only"
                    }
                )
            } else {
                format!("{} · {}", grant.name, strings::GRANT_EXPIRED)
            };
            body = body.child(
                row()
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(p.edge)
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(label(label_text).font_weight(FontWeight::MEDIUM))
                            .child(
                                label(format!(
                                    "{} · {}/{}",
                                    grant.account, grant.bucket, grant.prefix
                                ))
                                .text_size(px(12.))
                                .text_color(p.quiet),
                            ),
                    )
                    .child(
                        label(strings::REVOKE)
                            .id(SharedString::from(id.clone()))
                            .cursor_pointer()
                            .text_color(p.blue)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.revoke(id.clone(), cx)),
                            ),
                    ),
            );
        }
        body
    }

    pub(super) fn load_grants(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.cloud.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = client.grants().await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(grants) => this.grants = grants,
                    Err(e) => this.notice = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn revoke(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.cloud.clone() else {
            return;
        };
        if self.saving {
            return;
        }
        self.saving = true;
        cx.spawn(async move |this, cx| {
            let result = client.revoke(id.clone()).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => this.grants.retain(|g| g.id != id),
                    Err(e) => {
                        if let Some(editor) = &mut this.editor {
                            editor.error = Some(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn create_grant(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let client = self.cloud.clone().ok_or(strings::STATE_UNAVAILABLE)?;
        let loc = self
            .browser
            .current()
            .ok_or(strings::CHOOSE_SCOPE)?
            .loc
            .clone();
        let account = self.browser.account(loc.account);
        let name = self
            .editor
            .as_ref()
            .unwrap()
            .field
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if name.is_empty() {
            return Err(strings::MISSING_NAME.into());
        }
        let command = std::env::current_exe().map_err(|_| strings::MCP_PATH)?;
        let source = Source {
            account: account.id.clone(),
            revision: account.revision,
            bucket: loc.bucket,
        };
        let preview = self.editor.as_ref().is_some_and(|e| e.preview_access);
        self.saving = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = if preview {
                client.grant_with_preview(source, loc.prefix, name).await
            } else {
                client.grant(source, loc.prefix, name).await
            };
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.saving = false;
                    match result {
                        Ok((grant, token)) => {
                            let config = serde_json::json!({
                                "mcpServers": {(grant.name.clone()): {
                                    "command": command,
                                    "args": ["--mcp"],
                                    "env": {"RUMMIO_GRANT": token}
                                }}
                            });
                            cx.write_to_clipboard(ClipboardItem::new_string(config.to_string()));
                            this.grants.push(grant);
                            this.editor = None;
                            this.notice = Some(strings::GRANT_CREATED.into());
                            this.focus.focus(window, cx);
                        }
                        Err(error) => {
                            if let Some(e) = &mut this.editor {
                                e.error = Some(error.to_string());
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
