use super::*;
use crate::sample::Entry;

impl Workspace {
    pub(super) fn pane(
        &self,
        i: usize,
        width: f32,
        last: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        let tab = &self.browser.tabs[i];
        let account = tab.loc.account;
        let active = self.browser.active == i;
        let mut pane = col()
            .id(("pane", i))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .when(!last, |el| el.border_r_1().border_color(p.edge))
            .when(self.browser.pair.is_some(), |el| {
                el.child(
                    row()
                        .id("identity")
                        .h(px(36.))
                        .pl(px(15.))
                        .gap(px(8.))
                        .flex_none()
                        .border_b_1()
                        .border_color(p.edge)
                        .when(active, |el| el.bg(p.tint))
                        .child(dot(account))
                        .child(
                            label(self.browser.account(account).name.clone())
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            label(self.browser.region(&tab.loc).map_or("—", |r| r.code))
                                .text_size(px(12.))
                                .text_color(p.quiet),
                        )
                        .on_click(Self::click(Command::Focus(i), cx)),
                )
            })
            .child(self.toolbar(i, width, last, cx))
            .child(self.header(i, width, cx).border_b_1().border_color(p.edge));
        if tab.rows.is_empty() {
            let denied = tab.listing == Listing::Denied;
            let failure = if let Listing::Failed(message) = &tab.listing {
                Some(message.as_str())
            } else {
                None
            };
            let (name, message) = if let Some(error) = failure {
                ("circle-alert", error)
            } else if tab.listing == Listing::Pending {
                ("loader", crate::strings::LOADING)
            } else if denied {
                ("lock-keyhole", crate::strings::DENIED_TITLE)
            } else if tab.filter.is_empty() {
                ("folder-open", crate::strings::EMPTY_FOLDER)
            } else {
                ("search", crate::strings::NO_MATCHES)
            };
            let mut empty = col()
                .flex_1()
                .justify_center()
                .items_center()
                .gap(px(12.))
                .child(icon(name, 35., p.quiet))
                .child(
                    label(message.to_owned())
                        .max_w_full()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.)),
                )
                .child(
                    label(format!(
                        "{} · {}",
                        self.browser.account(account).name,
                        self.browser.uri(&tab.loc)
                    ))
                    .text_color(p.text)
                    .max_w_full(),
                );
            if denied || failure.is_some() {
                let mut loc = tab.loc.clone();
                loc.account = AccountId::DEV;
                empty = empty.child(
                    row()
                        .gap(px(14.))
                        .child(
                            label(crate::strings::RETRY)
                                .id("retry")
                                .cursor_pointer()
                                .text_color(p.blue)
                                .on_click(Self::click(Command::Refresh(i), cx)),
                        )
                        .when(
                            account == AccountId::PRODUCTION && self.browser.region(&loc).is_some(),
                            |el| {
                                el.child(
                                    label(crate::strings::OPEN_WITH_TOS_DEV)
                                        .id("switch")
                                        .cursor_pointer()
                                        .text_color(p.blue)
                                        .on_click(Self::click(Command::Open(loc), cx)),
                                )
                            },
                        ),
                );
            }
            pane = pane.child(empty);
        } else {
            pane = pane.child(
                uniform_list(
                    "objects",
                    tab.rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let tab = &this.browser.tabs[i];
                        range
                            .map(|index| {
                                let entry = tab.rows[index].clone();
                                let selected = tab.selected.as_ref() == Some(&entry);
                                this.table_row(&entry, tab, width, selected, active)
                                    .id(("entry", index))
                                    .rounded(px(6.))
                                    .when(!selected && index % 2 == 1, |el| el.bg(p.band))
                                    .when(!selected, |el| el.hover(move |s| s.bg(p.hover)))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            this.dispatch(Command::Focus(i), window, cx);
                                            this.browser.current_mut().selected =
                                                Some(entry.clone());
                                            if event.click_count() == 2 {
                                                this.enter();
                                            }
                                        },
                                    ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&tab.scroll)
                .flex_1()
                .w_full()
                .px(px(8.))
                .py(px(5.)),
            );
        }
        pane
    }

    fn columns(width: f32) -> impl Iterator<Item = (Column, f32)> {
        let (size, kind, modified) = if width > 760. {
            (92., 94., 145.)
        } else if width > 575. {
            (88., 87., 142.)
        } else if width > 440. {
            (85., 88., 0.)
        } else {
            (78., 0., 0.)
        };
        [
            (Column::Size, size),
            (Column::Kind, kind),
            (Column::Storage, if width > 760. { 100. } else { 0. }),
            (Column::Modified, modified),
        ]
        .into_iter()
        .filter(|(_, width)| *width > 0.)
    }

    fn cell(col: Column, width: f32) -> Div {
        row()
            .flex_none()
            .w(px(width))
            .h(px(16.))
            .pl(px(8.))
            .when(col == Column::Size, |el| el.pr(px(15.)).justify_end())
    }

    fn header(&self, i: usize, width: f32, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let tab = &self.browser.tabs[i];
        let header = |cell: Div, col: Column| {
            let title = match col {
                Column::Name => crate::strings::NAME,
                Column::Size => crate::strings::SIZE,
                Column::Kind => crate::strings::TYPE,
                Column::Storage => crate::strings::STORAGE_CLASS,
                Column::Modified => crate::strings::MODIFIED,
            };
            cell.id(title)
                .cursor_pointer()
                .gap(px(3.))
                .child(title)
                .when_some(tab.sort.filter(|(c, _)| *c == col), |el, (_, desc)| {
                    el.child(icon(
                        if desc { "chevron-down" } else { "chevron-up" },
                        12.,
                        p.blue,
                    ))
                })
                .on_click(Self::click(Command::Sort(i, col), cx))
        };
        row()
            .flex_none()
            .h(px(31.))
            .px(px(if width <= 440. { 11. } else { 28. }))
            .text_size(px(12.))
            .text_color(p.quiet)
            .font_weight(FontWeight::MEDIUM)
            .child(header(row().flex_1().min_w_0(), Column::Name))
            .children(
                Self::columns(width).map(|(col, w)| {
                    header(Self::cell(col, w).border_l_1().border_color(p.edge), col)
                }),
            )
    }

    fn table_row(
        &self,
        entry: &Entry,
        tab: &crate::browser::Tab,
        width: f32,
        selected: bool,
        active: bool,
    ) -> Div {
        let p = self.colors;
        row()
            .flex_none()
            .w_full()
            .overflow_hidden()
            .h(px(35.))
            .px(px(if width <= 440. { 3. } else { 20. }))
            .text_size(px(12.5))
            .text_color(if selected && active {
                rgb(0xffffff)
            } else {
                p.text
            })
            .when(selected, |el| el.bg(if active { p.select } else { p.tint }))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(9.))
                    .pr(px(6.))
                    .child(glyph(tab.kind(entry), false))
                    .child(
                        label(entry.name.to_string())
                            .text_size(px(13.))
                            .when(!(selected && active), |el| el.text_color(p.ink)),
                    ),
            )
            .children(Self::columns(width).map(|(col, w)| {
                Self::cell(col, w).child(label(match col {
                    Column::Name => entry.name.to_string(),
                    Column::Size => entry.size.to_string(),
                    Column::Kind => tab.kind(entry).into(),
                    Column::Storage => entry.storage(tab.loc.account).into(),
                    Column::Modified => entry.modified.to_string(),
                }))
            }))
    }

    fn toolbar(&self, i: usize, width: f32, last: bool, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let tab = &self.browser.tabs[i];
        let loc = &tab.loc;
        let mut bar = row()
            .h(px(49.))
            .flex_none()
            .px(px(if width < 500. { 5. } else { 12. }))
            .border_b_1()
            .border_color(p.edge);
        if width >= 285. {
            for (next, disabled, title, icon_name) in [
                (
                    false,
                    tab.back.is_empty(),
                    crate::strings::BACK,
                    "chevron-left",
                ),
                (
                    true,
                    tab.forward.is_empty(),
                    crate::strings::FORWARD,
                    "chevron-right",
                ),
            ] {
                if next && width <= 440. {
                    continue;
                }
                bar = if disabled {
                    bar.child(
                        center()
                            .size(px(29.))
                            .flex_none()
                            .opacity(0.45)
                            .child(icon(icon_name, 19., p.quiet)),
                    )
                } else {
                    bar.child(self.tool(icon_name, title, Command::History(i, next), cx))
                };
            }
            if width > 440. {
                bar = bar.child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(p.edge));
            }
        }
        if let Some(editor) = self
            .editor
            .as_ref()
            .filter(|e| self.browser.active == i && !e.mode.modal())
        {
            return bar
                .child(div().flex_1().min_w_0().child(Input::new(&editor.field)))
                .when_some(editor.error.clone(), |el, error| {
                    el.child(label(error).text_color(rgb(0xdd5344)))
                })
                .child(self.tool("x", crate::strings::CANCEL, Command::Cancel, cx));
        }
        let mut path = row().min_w_0().overflow_hidden().gap(px(4.));
        let mut target = Location::new(loc.account, &loc.bucket, "");
        let crumb = |index: usize, text: String, location: Location| {
            label(text)
                .id(("crumb", index))
                .cursor_pointer()
                .flex_none()
                .when(location == *loc, |el| el.font_weight(FontWeight::SEMIBOLD))
                .hover(move |s| s.text_color(p.blue))
                .on_click(Self::click(Command::Navigate(i, location), cx))
        };
        path = path.child(icon("database", 15., p.blue)).child(crumb(
            0,
            loc.bucket.clone(),
            target.clone(),
        ));
        for (index, part) in loc.prefix.split_inclusive('/').enumerate() {
            target.prefix.push_str(part);
            path = path.child(icon("chevron-right", 13., p.quiet)).child(crumb(
                index + 1,
                part.trim_end_matches('/').to_string(),
                target.clone(),
            ));
        }
        let filtering = !tab.filter.is_empty();
        bar = bar
            .child(
                row()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(path.justify_end())
                    .child(
                        self.tool(
                            "arrow-up-right",
                            crate::strings::EDIT_LOCATION,
                            Command::BeginEdit(i, Edit::Path),
                            cx,
                        )
                        .w(px(23.)),
                    )
                    .when(width >= 400., |el| {
                        el.child(self.tool(
                            "star",
                            crate::strings::TOGGLE_FAVORITE,
                            Command::Favorite(i),
                            cx,
                        ))
                    }),
            )
            .when(width >= 380., |el| {
                el.child(self.tool(
                    "refresh-cw",
                    crate::strings::REFRESH,
                    Command::Refresh(i),
                    cx,
                ))
            })
            .child(
                self.tool(
                    "search",
                    crate::strings::FILTER_FOLDER,
                    Command::BeginEdit(i, Edit::Filter),
                    cx,
                )
                .when(filtering, |el| el.bg(p.tint)),
            );
        if last {
            bar = bar
                .when(width > 440., |el| {
                    el.child(div().w(px(1.)).h(px(16.)).mx(px(5.)).bg(p.edge))
                })
                .child(self.tool("columns-2", crate::strings::SPLIT_VIEW, Command::Split, cx))
                .child(self.tool(
                    "panel-right",
                    crate::strings::TOGGLE_INSPECTOR,
                    Command::Inspector,
                    cx,
                ));
        }
        bar
    }
}
