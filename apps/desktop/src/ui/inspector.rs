use super::*;

impl Workspace {
    pub(super) fn inspector(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let tab = self.browser.current();
        let loc = &tab.loc;
        let panel = col()
            .h_full()
            .flex_none()
            .w(px(width))
            .bg(p.wash)
            .border_l_1()
            .border_color(p.edge)
            .child(
                row()
                    .h(px(49.))
                    .flex_none()
                    .justify_between()
                    .pl(px(18.))
                    .pr(px(12.))
                    .border_b_1()
                    .border_color(p.edge)
                    .child(
                        label(crate::strings::INSPECTOR)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.)),
                    )
                    .child(self.tool("x", crate::strings::HIDE_INSPECTOR, Command::Inspector, cx)),
            );
        let name = tab.selected_name();
        let data = self.data_target();
        let key = format!("{}{}", loc.prefix, name);
        let kind = data
            .as_ref()
            .map(|(_, format)| format.label())
            .or_else(|| tab.selected.as_ref().map(|entry| tab.kind(entry)))
            .unwrap_or(crate::strings::FOLDER);
        let info = match tab.selected.as_ref() {
            None => crate::strings::CURRENT_LOCATION.to_string(),
            Some(e) if tab.detections.contains_key(name) => {
                if e.folder() {
                    crate::strings::FOLDER.to_owned()
                } else {
                    e.size.to_string()
                }
            }
            Some(e) if e.folder() && kind == "Lance" => crate::strings::LANCE_DIRECTORY.into(),
            Some(e) if e.folder() => kind.into(),
            Some(e) => format!("{} · {}", kind, e.size),
        };
        let section = |title| {
            div()
                .mt(px(15.))
                .pt(px(19.))
                .mb(px(9.))
                .border_t_1()
                .border_color(p.edge)
                .font_weight(FontWeight::SEMIBOLD)
                .child(label(title))
        };
        let field = |title, value: String| {
            row()
                .h(px(29.))
                .justify_between()
                .gap(px(8.))
                .child(label(title).flex_none().text_color(p.quiet))
                .child(label(value))
        };
        let button = |name, title| {
            row()
                .id(title)
                .h(px(31.))
                .px(px(11.))
                .gap(px(7.))
                .rounded(px(6.))
                .border_1()
                .border_color(p.edge)
                .bg(p.paper)
                .font_weight(FontWeight::MEDIUM)
                .child(icon(name, 14., p.ink))
                .child(title)
        };
        let body = col()
            .p(px(18.))
            .pt(px(26.))
            .text_size(px(12.5))
            .child(
                col()
                    .items_center()
                    .gap(px(5.))
                    .pb(px(8.))
                    .child(glyph(kind, true))
                    .child(
                        label(if name.is_empty() {
                            loc.label().to_owned()
                        } else {
                            name.to_owned()
                        })
                        .max_w_full()
                        .mt(px(8.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.)),
                    )
                    .child(label(info).text_color(p.quiet))
                    .child(
                        row()
                            .mt(px(12.))
                            .gap(px(9.))
                            .child(
                                button("copy", crate::strings::COPY_URI)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.tint))
                                    .on_click(Self::click(
                                        Command::Copy(format!("{}{}", self.browser.uri(loc), name)),
                                        cx,
                                    )),
                            )
                            .when(tab.selected.as_ref().is_some_and(|e| e.folder()), |el| {
                                let mut target = loc.clone();
                                target.prefix.push_str(name);
                                el.child(
                                    button("folder-open", crate::strings::OPEN)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(p.tint))
                                        .on_click(Self::click(
                                            Command::Navigate(self.browser.active, target),
                                            cx,
                                        )),
                                )
                            }),
                    ),
            )
            .map(|el| {
                #[cfg(feature = "parquet")]
                if self.selected_target().is_some()
                    && (!key.ends_with('/') || cfg!(any(feature = "lance", feature = "iceberg")))
                {
                    use rummio_core::{Detection, Format};
                    if tab.detecting.is_some() {
                        return el.child(
                            button("search", "Detecting…")
                                .mt(px(9.))
                                .text_color(p.quiet),
                        );
                    }
                    let result = tab.detections.get(name);
                    if result.is_some()
                        && let Some((_, format)) = &data
                    {
                        let text = match format {
                            Format::Lance => "Lance dataset",
                            Format::LanceFile => "Lance file · physical rows",
                            Format::Parquet => "Parquet file",
                            Format::Iceberg => "Iceberg · fixed metadata",
                        };
                        return el.child(
                            row()
                                .mt(px(9.))
                                .gap(px(6.))
                                .child(icon("check", 15., p.blue))
                                .child(label(text).flex_1())
                                .child(self.tool(
                                    "refresh-cw",
                                    "Detect again",
                                    Command::Detect,
                                    cx,
                                )),
                        );
                    }
                    let title = if result.is_some() {
                        "Detect again"
                    } else {
                        "Detect format"
                    };
                    let mut el = el.child(
                        button("search", title)
                            .mt(px(9.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.tint))
                            .on_click(Self::click(Command::Detect, cx)),
                    );
                    let status = div().mt(px(8.)).text_color(p.quiet);
                    let text = match result {
                        Some(Ok(Detection::ChooseMetadata)) => {
                            let mut loc = loc.clone();
                            loc.prefix = format!("{key}metadata/");
                            el = el.child(
                                button("folder-open", "Open metadata")
                                    .mt(px(9.))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.tint))
                                    .on_click(Self::click(
                                        Command::Navigate(self.browser.active, loc),
                                        cx,
                                    )),
                            );
                            "Select a metadata.json file to choose an Iceberg snapshot."
                        }
                        Some(Ok(Detection::Unknown)) => "No supported format detected.",
                        Some(Err(error)) => return el.child(status.child(error.clone())),
                        _ => return el,
                    };
                    return el.child(status.child(text));
                }
                el
            })
            .map(|el| {
                #[cfg(feature = "parquet")]
                if data.as_ref().is_some_and(|(_, format)| format.available()) {
                    return el.child(
                        button("eye", crate::strings::PREVIEW)
                            .mt(px(9.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.tint))
                            .on_click(Self::click(Command::Preview, cx)),
                    );
                }
                el
            })
            .when(
                data.as_ref()
                    .is_some_and(|(_, format)| tab.can_register(*format)),
                |el| {
                    el.child(
                        button("plus", "Add to Catalog…")
                            .mt(px(9.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.tint))
                            .on_click(Self::click(Command::Catalog(catalog::Form::Register), cx)),
                    )
                },
            )
            .when_some(
                tab.selected.as_ref().filter(|e| !e.folder()),
                |el, entry| {
                    el.child(section(crate::strings::OBJECT_DETAILS))
                        .child(field(crate::strings::SIZE, entry.size.to_string()))
                        .child(field(
                            crate::strings::STORAGE_CLASS,
                            entry.storage(loc.account).into(),
                        ))
                        .child(field(crate::strings::MODIFIED, entry.modified.to_string()))
                },
            )
            .when(self.inspection_target().is_some(), |el| {
                let result = self.properties.as_ref().and_then(|p| p.result.as_ref());
                let title = if self.properties.is_some() && result.is_none() {
                    crate::strings::FETCHING
                } else {
                    crate::strings::FETCH_PROPERTIES
                };
                let mut el = el.child(
                    button("refresh-cw", title)
                        .mt(px(8.))
                        .cursor_pointer()
                        .on_click(Self::click(Command::Properties, cx)),
                );
                match result {
                    Some(Ok(props)) => {
                        for (title, value) in [
                            (crate::strings::ETAG, &props.etag),
                            (crate::strings::VERSION, &props.version),
                            (crate::strings::CONTENT_TYPE, &props.content_type),
                        ] {
                            if let Some(value) = value {
                                let copy = value.clone();
                                el = el.child(
                                    field(title, value.clone())
                                        .id(title)
                                        .cursor_pointer()
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(copy.clone()).build(w, cx)
                                        })
                                        .on_click(Self::click(Command::Copy(value.clone()), cx)),
                                );
                            }
                        }
                    }
                    Some(Err(e)) => {
                        el = el.child(div().mt(px(8.)).child(e.clone()));
                    }
                    None => {}
                }
                el
            })
            .child(section(crate::strings::LOCATION))
            .child(
                row()
                    .h(px(29.))
                    .gap(px(6.))
                    .child(label(crate::strings::ACCOUNT).flex_1().text_color(p.quiet))
                    .child(dot(loc.account))
                    .child(self.browser.account(loc.account).name.clone()),
            )
            .child(field(
                crate::strings::REGION,
                self.browser.region(loc).map_or("—", |r| r.code).into(),
            ))
            .child(field(crate::strings::BUCKET, loc.bucket.clone()))
            .child(
                row()
                    .h(px(29.))
                    .justify_between()
                    .child(
                        label(if name.is_empty() {
                            crate::strings::PREFIX
                        } else {
                            crate::strings::KEY
                        })
                        .text_color(p.quiet),
                    )
                    .child(self.tool(
                        "copy",
                        crate::strings::COPY_KEY,
                        Command::Copy(key.clone()),
                        cx,
                    )),
            )
            .child(
                col()
                    .font_family("Menlo")
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child(if key.is_empty() {
                        crate::strings::ROOT.into()
                    } else {
                        loc.prefix.clone()
                    })
                    .child(name.to_owned()),
            );
        panel.child(
            div()
                .id("inspector-body")
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
    }

    pub(super) fn footer(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let tab = self.browser.current();
        let denied = tab.listing == Listing::Denied;
        let count = if denied {
            crate::strings::ACCESS_DENIED.into()
        } else {
            crate::strings::selection(tab.rows.len(), tab.selected.is_some())
        };
        if self.browser.account(tab.loc.account).binding.is_some() {
            let u = tab.io.usage();
            let count = if tab.start == 0 {
                count
            } else {
                format!("{}+ · {count}", tab.start)
            };
            let first = u
                .first_batch
                .map(|t| format!("{} ms", t.as_millis()))
                .unwrap_or_else(|| "—".into());
            let status = u
                .last_status
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into());
            let details = format!(
                "Logical LIST {}   HEAD {}   GET {}     HTTP {}     Retries {}     Operator hits {}     First batch {}",
                u.logical_lists,
                u.logical_stats,
                u.logical_reads,
                status,
                u.retries,
                u.operator_hits,
                first
            );
            return col()
                .flex_none()
                .bg(p.wash)
                .border_t_1()
                .border_color(p.edge)
                .text_color(p.text)
                .text_size(px(11.5))
                .when(self.details, |el| {
                    el.child(row().justify_end().h(px(32.)).px(px(16.)).child(details))
                })
                .child(
                    row()
                        .px(px(16.))
                        .h(px(34.))
                        .gap(px(12.))
                        .child(label(count))
                        .when(tab.resume.is_some(), |el| {
                            el.child(
                                label(crate::strings::NEXT_PAGE)
                                    .id("more")
                                    .cursor_pointer()
                                    .text_color(p.blue)
                                    .on_click(Self::click(Command::More, cx)),
                            )
                        })
                        .when(tab.request.is_some() && tab.resume.is_none(), |el| {
                            el.child(
                                label(crate::strings::CANCEL)
                                    .id("stop-load")
                                    .cursor_pointer()
                                    .on_click(Self::click(Command::Cancel, cx)),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            row()
                                .id("io")
                                .cursor_pointer()
                                .gap(px(10.))
                                .hover(move |s| s.text_color(p.blue))
                                .child(icon("activity", 15., p.blue))
                                .child(format!(
                                    "HTTP   LIST {}   HEAD {}   GET {}    {} B    {}",
                                    u.lists, u.heads, u.gets, u.bytes, first
                                ))
                                .child(icon(
                                    if self.details {
                                        "chevron-up"
                                    } else {
                                        "chevron-down"
                                    },
                                    13.,
                                    p.text,
                                ))
                                .on_click(Self::click(Command::Details, cx)),
                        ),
                );
        }
        let (bytes, latency, status) = if denied {
            ("320 B", "41 ms", "403")
        } else if tab.loc.account == AccountId::ARCHIVE {
            ("4.6 KB", "126 ms", "200")
        } else if tab.rows.is_empty() && tab.filter.is_empty() {
            ("420 B", "34 ms", "200")
        } else {
            ("7.8 KB", "84 ms", "200")
        };
        col()
            .flex_none()
            .bg(p.wash)
            .border_t_1()
            .border_color(p.edge)
            .text_size(px(11.5))
            .text_color(p.text)
            .when(self.details, |el| {
                el.child(
                    row()
                        .justify_end()
                        .h(px(32.))
                        .px(px(18.))
                        .gap(px(16.))
                        .child(crate::strings::DEMO_DATA)
                        .child(crate::strings::RETRIES_0)
                        .child(crate::strings::CACHE_HITS_0)
                        .child(format!("HTTP {status}")),
                )
            })
            .child(
                row()
                    .h(px(33.))
                    .px(px(18.))
                    .justify_between()
                    .child(label(count))
                    .child(
                        row()
                            .id("io")
                            .cursor_pointer()
                            .gap(px(12.))
                            .hover(move |s| s.text_color(p.blue))
                            .child(icon("activity", 15., p.blue))
                            .child(crate::strings::I_O)
                            .child(crate::strings::LIST_1)
                            .child(crate::strings::HEAD_0)
                            .child(crate::strings::GET_0)
                            .child(bytes)
                            .child(latency)
                            .child(icon(
                                if self.details {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                },
                                13.,
                                p.text,
                            ))
                            .on_click(Self::click(Command::Details, cx)),
                    ),
            )
    }
}
