use super::*;
use crate::strings;
use gpui_kit::component::scroll::ScrollableElement;

pub(super) struct CompatibleFields {
    pub(super) endpoint: Entity<InputState>,
    pub(super) region: Entity<InputState>,
}

impl CompatibleFields {
    pub(super) fn new(
        endpoint: &str,
        region: &str,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        Self {
            endpoint: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://storage.example.com")
                    .default_value(endpoint.to_owned())
            }),
            region: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. us-east-1 or auto")
                    .default_value(region.to_owned())
            }),
        }
    }
}

pub(super) struct CredentialFields {
    access_key: Entity<InputState>,
    secret: Entity<InputState>,
    token: Option<Entity<InputState>>,
}

impl CredentialFields {
    pub(super) fn new(key: String, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            access_key: cx.new(|cx| InputState::new(window, cx).default_value(key)),
            secret: cx.new(|cx| InputState::new(window, cx).masked(true)),
            token: None,
        }
    }

    pub(super) fn read(&self, cx: &App) -> Result<rummio_core::Credentials, String> {
        let token = if let Some(input) = &self.token {
            let value = input.read(cx).value();
            if value.trim().is_empty() {
                return Err(strings::TOKEN_REQUIRED.into());
            }
            value.to_string()
        } else {
            String::new()
        };
        rummio_core::Credentials::new(
            self.access_key.read(cx).value().to_string(),
            self.secret.read(cx).value().to_string(),
            token,
        )
        .map_err(|e| e.to_string())
    }
}

fn account_field(title: &'static str, input: &Entity<InputState>) -> Div {
    col()
        .gap(px(5.))
        .child(label(title).font_weight(FontWeight::MEDIUM))
        .child(Input::new(input).aria_label(title))
}

impl Workspace {
    fn choice(&self, caption: &'static str, selected: bool) -> Stateful<Div> {
        let p = self.colors;
        center()
            .id(caption)
            .flex_1()
            .gap(px(7.))
            .h(px(35.))
            .rounded(px(7.))
            .bg(if selected { p.tint } else { p.paper })
            .cursor_pointer()
            .border_1()
            .border_color(if selected { p.blue } else { p.edge })
            .text_color(if selected { p.blue } else { p.text })
            .font_weight(FontWeight::MEDIUM)
            .when(!selected, |el| el.hover(move |s| s.bg(p.wash)))
    }

    fn account_form(
        &self,
        editor: &Editor,
        existing: Option<AccountId>,
        provider: Provider,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let providers = [
            (Provider::Tos, false, "cloud", strings::VOLCENGINE_TOS),
            (Provider::S3, false, "package", strings::AMAZON_S3),
            (Provider::S3, true, "database", strings::S3_COMPATIBLE),
        ];
        let mut body = col().p(px(3.)).gap(px(18.));
        let compatible = editor.compatible.is_some();
        if existing.is_none() {
            body = body.child(row().gap(px(8.)).children(providers.map(
                |(service, custom, shape, caption)| {
                    let selected = service == provider && compatible == custom;
                    self.choice(caption, selected)
                        .child(icon(shape, 16., if selected { p.blue } else { p.text }))
                        .child(caption)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !selected
                                && !this.saving
                                && let Some(editor) = &mut this.editor
                            {
                                editor.mode = Edit::Account(None, service);
                                editor.compatible =
                                    custom.then(|| CompatibleFields::new("", "", window, cx));
                                editor.regions = if custom {
                                    vec![]
                                } else {
                                    vec![service.regions()[0].clone()]
                                };
                                editor.discover = true;
                                editor.error = None;
                                cx.notify();
                            }
                        }))
                },
            )));
        }
        let mut fields = col().flex_1().min_w_0().gap(px(14.));
        if existing.is_some() {
            let (_, _, shape, caption) = providers
                .into_iter()
                .find(|v| v.0 == provider && v.1 == compatible)
                .unwrap();
            fields = fields.child(
                row()
                    .gap(px(7.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon(shape, 16., p.blue))
                    .child(caption),
            );
        }
        fields = fields.child(account_field(strings::ACCOUNT_NAME, &editor.field));
        fields = self.credential_fields(fields, editor, existing.is_some(), cx);
        let connection = match &editor.compatible {
            Some(inputs) => self.compatible_form(inputs, editor.discover, cx),
            None => self.account_regions(editor, provider, cx),
        };
        body.child(
            div().flex().gap(px(24.)).child(fields).child(
                connection
                    .w(px(316.))
                    .flex_none()
                    .pl(px(22.))
                    .border_l_1()
                    .border_color(p.edge),
            ),
        )
    }

    fn compatible_form(
        &self,
        fields: &CompatibleFields,
        discover: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let endpoint = fields.endpoint.clone();
        let hint = |text: &'static str| {
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(p.quiet)
                .child(text)
        };
        col()
            .gap(px(14.))
            .child(
                col()
                    .gap(px(5.))
                    .child(
                        account_field(strings::ENDPOINT, &fields.endpoint)
                            .id("compatible-endpoint")
                            .tooltip(move |w, cx| {
                                let address = rummio_core::https_endpoint(&endpoint.read(cx).value())
                                    .unwrap_or_else(|_| strings::INVALID_HTTPS_ENDPOINT.into());
                                Tooltip::new(address).build(w, cx)
                            }),
                    )
                    .child(hint(
                        "Use the service’s HTTPS address without a bucket or path.",
                    )),
            )
            .child(
                col()
                    .gap(px(5.))
                    .child(account_field(strings::SIGNING_REGION, &fields.region))
                    .child(hint(
                        "Use your provider’s signing region. Changing it leaves the endpoint unchanged.",
                    )),
            )
            .child(
                col()
                    .gap(px(5.))
                    .child(
                        row()
                            .id("compatible-discover")
                            .gap(px(8.))
                            .cursor_pointer()
                            .child(self.checkbox(discover))
                            .child(strings::AUTO_DISCOVERY)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.discover ^= true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(hint("Turn off if you can’t list buckets.")),
            )
    }

    fn credential_fields(
        &self,
        mut fields: Div,
        editor: &Editor,
        existing: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        if let Some(inputs) = &editor.credentials {
            fields = fields
                .child(account_field(strings::ACCESS_KEY_ID, &inputs.access_key))
                .child(account_field(strings::SECRET_ACCESS_KEY, &inputs.secret))
                .child(
                    row()
                        .id("use-token")
                        .gap(px(8.))
                        .cursor_pointer()
                        .child(self.checkbox(inputs.token.is_some()))
                        .child(strings::USE_SESSION_TOKEN)
                        .on_click(cx.listener(Self::toggle_token)),
                )
                .when_some(inputs.token.as_ref(), |el, token| {
                    el.child(Input::new(token).aria_label(strings::SESSION_TOKEN))
                });
        } else {
            fields = fields.child(
                col()
                    .gap(px(5.))
                    .child(label(strings::ACCESS_KEY_ID).font_weight(FontWeight::MEDIUM))
                    .child(self.saved_access_key(editor)),
            );
        }
        if existing && editor.saved_key.is_some() {
            fields = fields.child(
                row().child(
                    label(if editor.credentials.is_some() {
                        strings::KEEP_CREDENTIALS
                    } else {
                        strings::REPLACE_CREDENTIALS
                    })
                    .id("replace-credentials")
                    .text_color(p.blue)
                    .cursor_pointer()
                    .on_click(cx.listener(Self::toggle_credentials)),
                ),
            );
        }
        fields.child(
            row()
                .gap(px(6.))
                .text_color(p.quiet)
                .text_size(px(12.))
                .child(icon("lock-keyhole", 13., p.quiet))
                .child(strings::KEYCHAIN_HINT),
        )
    }

    fn toggle_token(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(editor) = &mut self.editor
            && let Some(inputs) = &mut editor.credentials
        {
            if inputs.token.take().is_none() {
                let token = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(strings::SESSION_TOKEN)
                        .masked(true)
                });
                token.update(cx, |input, cx| input.focus(window, cx));
                inputs.token = Some(token);
            } else {
                self.focus.focus(window, cx);
            }
            editor.error = None;
            cx.notify();
        }
    }

    fn toggle_credentials(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if editor.credentials.take().is_none() {
                let key = editor
                    .saved_key
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .cloned()
                    .unwrap_or_default();
                let inputs = CredentialFields::new(key, window, cx);
                inputs.access_key.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
                editor.credentials = Some(inputs);
            } else {
                self.focus.focus(window, cx);
            }
            editor.error = None;
            cx.notify();
        }
    }

    fn saved_access_key(&self, editor: &Editor) -> Div {
        let p = self.colors;
        match &editor.saved_key {
            None => div().text_color(p.quiet).child(strings::LOADING_KEY),
            Some(Err(message)) => div().text_color(p.text).child(message.clone()),
            Some(Ok(key)) => {
                let key = key.clone();
                row()
                    .px(px(10.))
                    .py(px(7.))
                    .gap(px(8.))
                    .bg(p.wash)
                    .rounded(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family("Menlo")
                            .text_size(px(12.))
                            .child(key.clone()),
                    )
                    .child(
                        center()
                            .id("copy-access-key")
                            .size(px(22.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover))
                            .tooltip(|w, cx| Tooltip::new(strings::COPY_ACCESS_KEY_ID).build(w, cx))
                            .child(icon("copy", 14., p.text))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(key.clone()))
                            }),
                    )
            }
        }
    }

    fn account_regions(&self, editor: &Editor, provider: Provider, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let regions = provider.regions();
        const ROW_HEIGHT: f32 = 44.;
        const GAP: f32 = 4.;
        const VISIBLE_ROWS: f32 = 6.;
        let mut choices = col().gap(px(GAP));
        for region in regions {
            let selected = editor.regions.contains(region);
            let saved = match editor.mode {
                Edit::Account(Some(id), _) => self.browser.account(id).config(region.clone()),
                _ => None,
            };
            let endpoint = saved
                .map(|config| config.endpoint(provider))
                .or_else(|| Network::Public.default_host(provider, region.code()));
            choices = choices.child(
                row()
                    .id(region.code())
                    .when_some(endpoint, |el, host| {
                        el.tooltip(move |w, cx| Tooltip::new(host.clone()).build(w, cx))
                    })
                    .flex_none()
                    .h(px(ROW_HEIGHT))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |el| el.bg(p.tint))
                    .when(!selected, |el| el.hover(move |s| s.bg(p.wash)))
                    .child(self.checkbox(selected))
                    .child(
                        col()
                            .child(label(region.name()).font_weight(FontWeight::MEDIUM))
                            .child(
                                label(region.code().to_owned())
                                    .text_color(p.quiet)
                                    .text_size(px(11.5)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = &mut this.editor {
                            if selected {
                                editor.regions.retain(|r| r != region);
                            } else {
                                editor.regions.push(region.clone());
                            }
                            editor.error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        col()
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .h(px(26.))
                    .child(label(strings::ENABLED_REGIONS).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        label(format!("{} / {}", editor.regions.len(), regions.len()))
                            .text_size(px(12.))
                            .text_color(p.quiet),
                    ),
            )
            .child(
                div()
                    .max_h(px((ROW_HEIGHT + GAP) * VISIBLE_ROWS - GAP))
                    .overflow_y_scrollbar()
                    .id(("region-list", provider as usize))
                    .child(choices),
            )
    }

    pub(super) fn checkbox(&self, checked: bool) -> Div {
        let p = self.colors;
        center()
            .flex_none()
            .size(px(15.))
            .rounded(px(4.))
            .border_1()
            .border_color(if checked { p.select } else { p.quiet })
            .bg(if checked { p.select } else { p.paper })
            .when(checked, |el| el.child(icon("check", 12., rgb(0xffffff))))
    }

    fn scope(&self, id: AccountId, region: &Region) -> Div {
        let p = self.colors;
        row()
            .gap(px(7.))
            .text_color(p.text)
            .child(dot(id))
            .child(label(self.browser.account(id).name.clone()))
            .child(icon("chevron-right", 14., p.quiet))
            .child(
                label(region.name())
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(matches!(region, Region::Preset { .. }), |el| {
                el.child(
                    label(region.code().to_owned())
                        .text_size(px(12.))
                        .flex_none()
                        .text_color(p.quiet),
                )
            })
    }

    fn network_form(
        &self,
        editor: &Editor,
        id: AccountId,
        region: Region,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let account = self.browser.account(id);
        let provider = account.provider;
        let options = [
            (Network::Public, "globe", crate::strings::PUBLIC),
            (Network::Private, "lock-keyhole", crate::strings::PRIVATE),
            (
                Network::Custom,
                "sliders-horizontal",
                crate::strings::CUSTOM,
            ),
        ];
        let mut body = col()
            .gap(px(10.))
            .child(self.scope(id, &region))
            .child(
                label(crate::strings::NETWORK)
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt(px(9.)),
            )
            .child(
                row()
                    .gap(px(8.))
                    .children(options.map(|(network, shape, caption)| {
                        let region = region.clone();
                        let selected = editor.network == network;
                        self.choice(caption, selected)
                            .child(icon(shape, 15., if selected { p.blue } else { p.text }))
                            .child(caption)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.network = network;
                                    editor.error = None;
                                    if network.default_host(provider, region.code()).is_none() {
                                        editor
                                            .field
                                            .update(cx, |input, cx| input.focus(window, cx));
                                    } else {
                                        this.focus.focus(window, cx);
                                    }
                                    cx.notify();
                                }
                            }))
                    })),
            )
            .child(
                label(crate::strings::ENDPOINT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt(px(5.)),
            );
        if let Some(endpoint) = editor.network.default_host(provider, region.code()) {
            body = body.child(
                row()
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(7.))
                    .rounded(px(6.))
                    .bg(p.wash)
                    .border_1()
                    .border_color(p.edge)
                    .child(
                        label(endpoint)
                            .font_family("Menlo")
                            .text_size(px(12.))
                            .flex_1(),
                    )
                    .child(
                        label(crate::strings::AUTO)
                            .text_color(p.quiet)
                            .text_size(px(11.5)),
                    ),
            );
        } else {
            body = body.child(Input::new(&editor.field));
        }
        body.child(
            row()
                .id("discover")
                .gap(px(10.))
                .mt(px(9.))
                .pt(px(15.))
                .border_t_1()
                .border_color(p.edge)
                .child(self.checkbox(editor.discover))
                .child(
                    col()
                        .gap(px(2.))
                        .child(
                            label(crate::strings::AUTO_DISCOVERY).font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            label(crate::strings::DISCOVERY_HINT)
                                .text_size(px(12.))
                                .text_color(p.quiet),
                        ),
                )
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.discover ^= true;
                        cx.notify();
                    }
                })),
        )
    }

    pub(super) fn dialog(&self, editor: &Editor, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let (title, button, body) = match editor.mode.clone() {
            Edit::Catalog(form) => self.catalog_form(form, editor, cx),
            Edit::Agents => (
                crate::strings::AGENT_ACCESS,
                crate::strings::COPY_LAUNCHER,
                self.agents_form(editor, cx),
            ),
            Edit::Account(id, provider) => {
                let (title, button) = if id.is_some() {
                    (
                        crate::strings::ACCOUNT_SETTINGS,
                        crate::strings::SAVE_CHANGES,
                    )
                } else {
                    (
                        crate::strings::ADD_CLOUD_ACCOUNT,
                        crate::strings::ADD_ACCOUNT,
                    )
                };
                (title, button, self.account_form(editor, id, provider, cx))
            }
            Edit::Bucket(id, region) => (
                crate::strings::ADD_BUCKET,
                crate::strings::ADD_AND_OPEN,
                col()
                    .gap(px(9.))
                    .child(self.scope(id, &region))
                    .child(
                        label(crate::strings::BUCKET_NAME)
                            .mt(px(6.))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(Input::new(&editor.field))
                    .when_some(editor.prefix.as_ref(), |el, prefix| {
                        el.child(
                            label(crate::strings::START_PREFIX).font_weight(FontWeight::MEDIUM),
                        )
                        .child(Input::new(prefix))
                    })
                    .child(
                        label(crate::strings::MANUAL_HINT)
                            .text_size(px(12.))
                            .text_color(p.quiet),
                    ),
            ),
            Edit::Network(id, region) => (
                crate::strings::REGION_SETTINGS,
                crate::strings::SAVE_CHANGES,
                self.network_form(editor, id, region, cx),
            ),
            _ => unreachable!("inline editors have no dialog"),
        };
        center()
            .absolute()
            .inset_0()
            .bg(rgba(0x131f354e))
            .occlude()
            .child(
                col()
                    .w(px(if matches!(editor.mode, Edit::Account(..)) {
                        760.
                    } else {
                        474.
                    }))
                    .max_h_full()
                    .p(px(24.))
                    .gap(px(17.))
                    .rounded(px(15.))
                    .shadow_lg()
                    .bg(p.paper)
                    .child(
                        row()
                            .justify_between()
                            .flex_none()
                            .child(
                                label(title)
                                    .text_size(px(18.))
                                    .line_height(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(self.tool("x", crate::strings::CLOSE, Command::Cancel, cx)),
                    )
                    .child(
                        div()
                            .id("form-body")
                            .overflow_y_scroll()
                            .min_h_0()
                            .child(body),
                    )
                    .when_some(editor.error.clone(), |el, error| {
                        el.child(label(error).flex_none().text_color(rgb(0xde5341)))
                    })
                    .child(
                        row()
                            .justify_end()
                            .gap(px(10.))
                            .flex_none()
                            .child(
                                center()
                                    .id("cancel")
                                    .h(px(32.))
                                    .px(px(15.))
                                    .cursor_pointer()
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.edge)
                                    .hover(move |s| s.bg(p.hover))
                                    .child(crate::strings::CANCEL)
                                    .on_click(Self::click(Command::Cancel, cx)),
                            )
                            .when(
                                editor.mode != Edit::Agents || self.browser.current().is_some(),
                                |el| {
                                    el.child(
                                        center()
                                            .id("submit")
                                            .h(px(32.))
                                            .px(px(16.))
                                            .bg(p.select)
                                            .rounded(px(7.))
                                            .cursor_pointer()
                                            .text_color(white())
                                            .child(if self.saving {
                                                crate::strings::SAVING
                                            } else {
                                                button
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.submit(window, cx)
                                            })),
                                    )
                                },
                            ),
                    ),
            )
    }
}
