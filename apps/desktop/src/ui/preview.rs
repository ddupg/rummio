use super::*;
use rummio_core::{
    Meter,
    preview::{COLUMNS, MAX_BYTES, Preview, ROWS, Request},
};
use std::sync::Arc;

pub(super) struct Panel {
    id: u64,
    target: cloud::Target,
    result: Option<Result<Arc<Preview>, String>>,
    abort: tokio::task::AbortHandle,
    choices: Vec<usize>,
    meter: Meter,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

impl Workspace {
    pub(super) fn show_preview(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(target) = self
            .preview
            .as_ref()
            .map(|p| p.target.clone())
            .or_else(|| self.selected_target())
        else {
            return;
        };
        self.preview_at(target, request, cx);
    }
    pub(super) fn preview_at(
        &mut self,
        target: cloud::Target,
        request: Request,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.cloud.clone() else {
            return;
        };
        self.next_request += 1;
        let id = self.next_request;
        let meter = Meter::limited(MAX_BYTES);
        self.browser.current_mut().io = meter.clone();
        let binding = target.clone();
        let usage = meter.clone();
        let task = tokio::spawn(async move {
            client
                .preview(target.source, &target.key, request, usage)
                .await
        });
        self.preview = Some(Panel {
            id,
            target: binding,
            result: None,
            choices: vec![],
            abort: task.abort_handle(),
            meter,
        });
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or(Err(rummio_core::Error::Stopped))
                .map(Arc::new)
                .map_err(|e| e.to_string());
            let _ = this.update(cx, |this, cx| {
                if let Some(panel) = this.preview.as_mut().filter(|p| p.id == id) {
                    if let Ok(view) = &result {
                        panel.choices = view.selected.clone();
                    }
                    panel.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn preview_panel(&self, panel: &Panel, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let mut body = col()
            .flex_1()
            .min_h_0()
            .size_full()
            .rounded(px(12.))
            .bg(p.paper)
            .shadow_lg()
            .overflow_hidden()
            .child(
                row()
                    .flex_none()
                    .px(px(18.))
                    .h(px(54.))
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(p.edge)
                    .child(glyph(
                        if panel.target.key.ends_with("metadata.json") {
                            "Iceberg"
                        } else if panel.target.key.to_ascii_lowercase().ends_with(".parquet") {
                            "Parquet"
                        } else {
                            "Lance"
                        },
                        false,
                    ))
                    .child(
                        label(panel.target.key.clone())
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(self.tool("x", crate::strings::CLOSE, Command::Cancel, cx)),
            );
        body = match &panel.result {
            None => body.child(center().flex_1().child(crate::strings::FETCHING)),
            Some(Err(error)) => body.child(center().flex_1().child(error.clone())),
            Some(Ok(data)) => body.child(self.table_preview(panel, data, cx)),
        };
        let u = panel.meter.usage();
        let latency = u
            .first_batch
            .map(|d| format!("{} ms", d.as_millis()))
            .unwrap_or_default();
        body = body.child(
            row()
                .flex_none()
                .bg(p.wash)
                .px(px(18.))
                .h(px(36.))
                .justify_between()
                .text_color(p.quiet)
                .child(label(format!(
                    "LIST {}    HEAD {}    GET {}    {} B    {}",
                    u.lists, u.heads, u.gets, u.bytes, latency
                )))
                .child(label(
                    panel
                        .result
                        .as_ref()
                        .and_then(|v| v.as_ref().ok())
                        .map(|data| data.details.first().cloned().unwrap_or_default())
                        .unwrap_or_default(),
                )),
        );
        center()
            .absolute()
            .inset_0()
            .p(px(40.))
            .bg(rgba(0x131f354e))
            .occlude()
            .child(body)
    }

    fn table_preview(&self, panel: &Panel, data: &Arc<Preview>, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let mut schema = col().gap(px(3.)).p(px(10.));
        for detail in data.details.iter().skip(1) {
            schema = schema.child(
                div()
                    .flex_none()
                    .p(px(8.))
                    .text_color(p.quiet)
                    .child(detail.clone()),
            );
        }
        for (i, field) in data.fields.iter().enumerate() {
            let selected = panel.choices.contains(&i);
            schema = schema.child(
                row()
                    .id(("field", i))
                    .flex_none()
                    .h(px(49.))
                    .rounded(px(6.))
                    .gap(px(9.))
                    .px(px(9.))
                    .when(selected, |el| el.bg(p.tint))
                    .cursor_pointer()
                    .child(self.checkbox(selected))
                    .child(
                        col().min_w_0().child(label(field.name.clone())).child(
                            label(field.kind.clone())
                                .text_color(p.quiet)
                                .text_size(px(11.)),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(panel) = &mut this.preview {
                            if selected {
                                panel.choices.retain(|&index| index != i);
                            } else if panel.choices.len() < COLUMNS {
                                panel.choices.push(i);
                                panel.choices.sort_unstable();
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        let action = |title: &'static str, enabled: bool, offset: usize, columns: Vec<usize>| {
            let version = data.version.clone();
            label(title)
                .id(title)
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
                .text_color(if enabled { p.blue } else { p.quiet })
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(p.tint))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_preview(
                                Request {
                                    offset,
                                    columns: columns.clone(),
                                    version: Some(version.clone()),
                                },
                                cx,
                            );
                        }))
                })
        };
        let left = col()
            .h_full()
            .w(px(236.))
            .flex_none()
            .border_r_1()
            .border_color(p.edge)
            .child(
                row().flex_none().px(px(16.)).h(px(40.)).bg(p.wash).child(
                    label(format!("Schema   {} / {}", panel.choices.len(), COLUMNS))
                        .font_weight(FontWeight::MEDIUM),
                ),
            )
            .child(
                div()
                    .id("schema")
                    .overflow_y_scroll()
                    .flex_1()
                    .child(schema),
            )
            .child(row().h(px(44.)).px(px(8.)).child(action(
                "Apply columns",
                !panel.choices.is_empty() && panel.choices != data.selected,
                0,
                panel.choices.clone(),
            )));
        let cell = |text: String| label(text).flex_1().min_w_0().px(px(12.));
        let header = row()
            .bg(p.wash)
            .flex_none()
            .h(px(40.))
            .child(label("#").w(px(70.)).pl(px(12.)))
            .children(
                data.selected
                    .iter()
                    .map(|&i| cell(data.fields[i].name.clone())),
            );
        let rows = data.clone();
        let list = uniform_list(
            ("preview-rows", panel.id as usize),
            data.rows.len(),
            move |range: std::ops::Range<usize>, _, _| {
                range
                    .map(|i| {
                        row()
                            .w_full()
                            .h(px(30.))
                            .when(i % 2 == 1, |el| el.bg(p.band))
                            .child(
                                label((rows.offset + i + 1).to_string())
                                    .w(px(70.))
                                    .pl(px(12.))
                                    .text_color(p.quiet),
                            )
                            .children(rows.rows[i].iter().cloned().map(cell))
                    })
                    .collect::<Vec<_>>()
            },
        )
        .w_full()
        .flex_1();
        let end = data.offset + data.rows.len();
        let nav = row()
            .flex_none()
            .px(px(12.))
            .h(px(44.))
            .border_t_1()
            .border_color(p.edge)
            .justify_between()
            .child(label(format!(
                "{}–{} of {}",
                (data.offset + 1).min(end),
                end,
                if data.exact {
                    data.total.to_string()
                } else {
                    format!("at least {}", data.total)
                }
            )))
            .child(
                row()
                    .gap(px(8.))
                    .child(action(
                        "Previous",
                        data.offset > 0,
                        data.offset.saturating_sub(ROWS),
                        data.selected.clone(),
                    ))
                    .child(action("Next", end < data.total, end, data.selected.clone())),
            );
        row().flex_1().min_h_0().child(left).child(
            col()
                .h_full()
                .min_w_0()
                .flex_1()
                .child(header)
                .child(list)
                .child(nav),
        )
    }
}
