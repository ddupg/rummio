use super::*;
use rummio_core::Format;
use rummio_core::catalog::{Change, Node};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Form {
    Group,
    Register,
    Move(Node),
    Remove(Node),
}
impl Workspace {
    pub(super) fn tables_tree(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let mut tree = col().mt(px(10.)).child(
            row()
                .pl(px(10.))
                .h(px(30.))
                .justify_between()
                .child(
                    label(crate::strings::TABLES)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.quiet),
                )
                .child(self.tool("plus", "New group", Command::Catalog(Form::Group), cx)),
        );
        let mut hidden: Option<&[String]> = None;
        for (i, entry) in self.catalog.iter().enumerate() {
            if hidden.is_some_and(|path| entry.path.starts_with(path)) {
                continue;
            }
            hidden = None;
            let id = entry.id;
            let collapsed = self.closed_groups.contains(&id);
            if collapsed {
                hidden = Some(&entry.path);
            }
            let mut line = row()
                .id(("table", i))
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .rounded(px(6.))
                .gap(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover));
            if let Some(t) = &entry.table {
                let tip = format!(
                    "{} · {}/{} · {}",
                    t.account,
                    t.bucket,
                    t.location,
                    match t.format {
                        Format::Lance => "Latest version",
                        Format::Iceberg => "Fixed metadata",
                        Format::Parquet => "Parquet file",
                        Format::LanceFile => "Lance file · physical rows",
                    }
                );
                line = line
                    .child(glyph(t.format.label(), false))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx));
            } else {
                line = line
                    .child(icon(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        14.,
                        p.quiet,
                    ))
                    .child(icon("folder-closed", 15., p.blue));
            }
            let name = entry.path.last().cloned().unwrap_or_default();
            tree = tree.child(
                row()
                    .pl(px(8. + (entry.path.len() - 1).min(6) as f32 * 12.))
                    .child(
                        line.child(label(name).flex_1())
                            .on_click(Self::click(Command::OpenTable(id), cx)),
                    )
                    .child(
                        center()
                            .id(("edit-entry", i))
                            .size(px(24.))
                            .cursor_pointer()
                            .rounded(px(5.))
                            .hover(move |s| s.bg(p.hover))
                            .child(icon("settings-2", 14., p.quiet))
                            .tooltip(|w, cx| Tooltip::new("Rename, move or remove").build(w, cx))
                            .on_click(Self::click(Command::Catalog(Form::Move(id)), cx)),
                    ),
            );
        }
        if self.catalog.is_empty() {
            tree = tree.child(
                div()
                    .pl(px(10.))
                    .text_size(px(12.))
                    .text_color(p.quiet)
                    .child("Add a table or file from the inspector."),
            );
        }
        tree
    }
    pub(super) fn catalog_value(&self, form: Form) -> String {
        match form {
            Form::Group => String::new(),
            Form::Register => self
                .data_target()
                .map(|(target, format)| {
                    let path = format.root(&target.key).unwrap_or(&target.key);
                    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    name.rsplit_once('.')
                        .filter(|(_, ext)| {
                            ext.eq_ignore_ascii_case("parquet") || ext.eq_ignore_ascii_case("lance")
                        })
                        .map_or(name, |(base, _)| base)
                        .to_owned()
                })
                .unwrap_or_default(),
            Form::Move(id) | Form::Remove(id) => self
                .catalog
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.path.join("/"))
                .unwrap_or_default(),
        }
    }
    pub(super) fn catalog_form(
        &self,
        form: Form,
        editor: &Editor,
        cx: &Context<Self>,
    ) -> (&'static str, &'static str, Div) {
        let p = self.colors;
        let mut body = col().gap(px(10.));
        let title =
            match form {
                Form::Remove(_) => {
                    return (
                        "Remove from Tables?",
                        "Remove",
                        body.child(label(self.catalog_value(form))).child(
                            div().text_color(p.quiet).child(
                                "Only the local entry will be removed. Groups must be empty.",
                            ),
                        ),
                    );
                }
                Form::Group => "New group",
                Form::Register => {
                    if let Some((t, format)) = self.data_target() {
                        body = body.child(div().text_color(p.quiet).text_size(px(12.)).child(
                            format!("{} · {}/{}", format.label(), t.source.bucket, t.key),
                        ));
                    }
                    "Add to Catalog"
                }
                Form::Move(id) => {
                    body = body.child(
                        row().justify_end().child(
                            label("Remove…")
                                .id("remove-entry")
                                .text_color(rgb(0xde5341))
                                .cursor_pointer()
                                .on_click(Self::click(Command::Catalog(Form::Remove(id)), cx)),
                        ),
                    );
                    "Rename or move"
                }
            };
        body = body
            .child(label("Group path and name"))
            .child(Input::new(&editor.field))
            .child(
                div()
                    .text_color(p.quiet)
                    .text_size(px(12.))
                    .child("Use / between existing groups. Enter a name alone for the root."),
            );
        let moving = match form {
            Form::Move(node) => self
                .catalog
                .iter()
                .find(|e| e.id == node && e.table.is_none()),
            _ => None,
        };
        let groups = self
            .catalog
            .iter()
            .filter(|e| e.table.is_none() && moving.is_none_or(|g| !e.path.starts_with(&g.path)))
            .map(|e| e.path.join("/"));
        if self.catalog.iter().any(|e| e.table.is_none()) {
            let mut choices = row().flex_wrap().gap(px(6.));
            for (i, group) in std::iter::once(String::new()).chain(groups).enumerate() {
                let text = if group.is_empty() {
                    "Root".to_owned()
                } else {
                    group.clone()
                };
                let input = editor.field.clone();
                choices = choices.child(
                    label(text)
                        .id(("destination", i))
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.wash)
                        .text_color(p.blue)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.tint))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let value = input.read(cx).value().to_string();
                            let name = value.rsplit('/').next().unwrap_or_default();
                            let value = if group.is_empty() {
                                name.to_owned()
                            } else {
                                format!("{group}/{name}")
                            };
                            input.update(cx, |field, cx| {
                                field.set_value(value, window, cx);
                                field.focus(window, cx);
                            });
                            if let Some(editor) = &mut this.editor {
                                editor.error = None;
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(choices);
        }
        (title, "Save", body)
    }
    pub(super) fn save_catalog(
        &mut self,
        form: Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let client = self
            .cloud
            .clone()
            .ok_or(crate::strings::STATE_UNAVAILABLE)?;
        let path = self
            .editor
            .as_ref()
            .unwrap()
            .field
            .read(cx)
            .value()
            .trim()
            .split('/')
            .map(str::to_owned)
            .collect();
        let change = match form {
            Form::Group => Change::Group(path),
            Form::Register => {
                let (target, format) = self
                    .data_target()
                    .filter(|(_, format)| self.browser.current().can_register(*format))
                    .ok_or("Select a table or detect the file format first.")?;
                Change::Register(path, target.source, target.key, format)
            }
            Form::Move(id) => Change::Move(id, path),
            Form::Remove(id) => Change::Remove(id),
        };
        self.saving = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = client.change_catalog(change).await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.saving = false;
                    match result {
                        Ok(entries) => {
                            this.catalog = entries;
                            this.closed_groups.clear();
                            this.editor = None;
                            this.focus.focus(window, cx);
                        }
                        Err(e) => {
                            if let Some(editor) = &mut this.editor {
                                editor.error = Some(e.to_string());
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
    pub(super) fn open_table(&mut self, id: Node, cx: &mut Context<Self>) {
        if matches!(id, Node::Group(_)) {
            if !self.closed_groups.insert(id) {
                self.closed_groups.remove(&id);
            }
            cx.notify();
            return;
        }
        let Some(t) = self
            .catalog
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.table.as_ref())
        else {
            return;
        };
        #[cfg(feature = "parquet")]
        if t.format.available() {
            let mut source = t.source.clone();
            if let Some((_, revision)) = self
                .browser
                .accounts
                .iter()
                .filter_map(|a| a.binding.as_ref())
                .find(|(id, _)| id == &source.account)
            {
                source.revision = *revision;
            }
            let target = cloud::Target {
                source,
                key: t.location.clone(),
            };
            self.preview_at(target, t.format, Default::default(), cx);
            return;
        }
        self.notice = Some(format!(
            "Enable the {} feature to preview this table.",
            t.format.label().to_ascii_lowercase()
        ));
    }
}
