use super::*;

impl Workspace {
    pub(super) fn sidebar(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let loc = &self.browser.current().loc;
        let heading = |text| {
            label(text)
                .mt(px(14.))
                .mb(px(6.))
                .pl(px(10.))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.quiet)
        };
        let item = || {
            row()
                .px(px(10.))
                .h(px(31.))
                .gap(px(9.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover))
        };
        let mut tree = col()
            .px(px(10.))
            .pt(px(4.))
            .child(heading(crate::strings::FAVORITES).mt(px(5.)));
        for (i, fav) in self.browser.favorites.iter().enumerate() {
            let path = format!(
                "{} · {}",
                self.browser.account(fav.account).name,
                self.browser.uri(fav)
            );
            tree = tree.child(
                item()
                    .id(("fav", i))
                    .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
                    .child(icon("folder-closed", 16., p.blue))
                    .child(label(fav.label().to_owned()).flex_1())
                    .child(dot(fav.account).size(px(6.)))
                    .on_click(Self::click(Command::Open(fav.clone()), cx)),
            );
        }
        let accounts = self.browser.accounts.iter().enumerate();
        let mut previous = None;
        for (index, account) in accounts
            .clone()
            .filter(|(_, a)| a.binding.is_some())
            .chain(accounts.filter(|(_, a)| a.binding.is_none()))
        {
            let live = account.binding.is_some();
            if previous != Some(live) {
                tree = tree.child(heading(if live {
                    crate::strings::CLOUD_ACCOUNTS
                } else {
                    crate::strings::SAMPLE_ACCOUNTS
                }));
                previous = Some(live);
            }
            let id = AccountId(index);
            let collapsed = self.collapsed.contains(&id);
            let shape = match account.provider {
                Provider::S3 => "package",
                Provider::Tos => "cloud",
            };
            let arrow = |folded| {
                icon(
                    if folded {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    13.,
                    p.quiet,
                )
            };
            let mut group = col().id(("account", index)).flex_none().mt(px(6.)).child(
                item()
                    .id("toggle")
                    .h(px(33.))
                    .gap(px(6.))
                    .px(px(5.))
                    .child(arrow(collapsed))
                    .child(icon(shape, 17., accent(id)))
                    .child(
                        label(account.name.clone())
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(
                        account.binding.is_some()
                            && account.regions.iter().any(|r| r.enabled && r.discover),
                        |el| {
                            let shape = match self.discovery.get(&id) {
                                Some(cloud::Discovery::Loading) => "loader",
                                Some(cloud::Discovery::Failed(_)) => "circle-alert",
                                None => "refresh-cw",
                            };
                            el.child(
                                self.tool(
                                    shape,
                                    crate::strings::REFRESH_BUCKETS,
                                    Command::Discover(id),
                                    cx,
                                )
                                .size(px(22.)),
                            )
                        },
                    )
                    .child(
                        self.tool(
                            "ellipsis",
                            crate::strings::ACCOUNT_SETTINGS,
                            Command::ManageAccount(id),
                            cx,
                        )
                        .size(px(23.)),
                    )
                    .on_click(Self::click(Command::Toggle(id), cx)),
            );
            if !collapsed {
                if let Some(cloud::Discovery::Failed(error)) = self.discovery.get(&id) {
                    let message = error.clone();
                    group = group.child(
                        label(crate::strings::DISCOVERY_FAILED)
                            .id("discovery-failure")
                            .pl(px(24.))
                            .text_size(px(12.))
                            .text_color(p.quiet)
                            .tooltip(move |w, cx| Tooltip::new(message.clone()).build(w, cx)),
                    );
                }
                for config in account.regions.iter().filter(|c| c.enabled) {
                    let region = config.region;
                    let folded = self.folded_regions.contains(&(id, region));
                    let title = format!("{} · {}", region.code, config.endpoint(account.provider));
                    let mut branch = col().id(region.code).flex_none().child(
                        item()
                            .id("region")
                            .pl(px(24.))
                            .pr(px(5.))
                            .gap(px(5.))
                            .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                            .child(arrow(folded))
                            .child(
                                label(region.name)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text),
                            )
                            .when(config.network != Network::Public, |el| {
                                el.child(icon(
                                    if config.network == Network::Private {
                                        "lock-keyhole"
                                    } else {
                                        "sliders-horizontal"
                                    },
                                    12.,
                                    p.quiet,
                                ))
                            })
                            .child(div().flex_1())
                            .child(
                                self.tool(
                                    "plus",
                                    crate::strings::ADD_BUCKET,
                                    Command::AddBucket(id, region),
                                    cx,
                                )
                                .size(px(21.)),
                            )
                            .child(
                                self.tool(
                                    "settings-2",
                                    crate::strings::REGION_SETTINGS,
                                    Command::RegionSettings(id, region),
                                    cx,
                                )
                                .size(px(21.)),
                            )
                            .on_click(Self::click(Command::Fold(id, region), cx)),
                    );
                    if !folded {
                        let mut buckets = account.visible_buckets(config).peekable();
                        let empty = buckets.peek().is_none();
                        for (i, bucket) in buckets.enumerate() {
                            let active = loc.account == id && loc.bucket == bucket.name;
                            let title = format!("{} · {}", bucket.name, region.code);
                            branch = branch.child(
                                item()
                                    .id(("bucket", i))
                                    .pl(px(58.))
                                    .gap(px(7.))
                                    .text_color(p.text)
                                    .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                                    .when(active, |el| {
                                        el.bg(rgba(0x237cf322))
                                            .text_color(p.blue)
                                            .font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .child(icon(
                                        "database",
                                        14.,
                                        if active { p.blue } else { p.quiet },
                                    ))
                                    .child(label(bucket.name.clone()))
                                    .on_click(Self::click(
                                        Command::Open(Location::new(id, &bucket.name, "")),
                                        cx,
                                    )),
                            );
                        }
                        if account.list_denied || empty || !config.discover {
                            let hint = if account.list_denied {
                                crate::strings::LIST_DENIED
                            } else if !config.discover {
                                crate::strings::DISCOVERY_DISABLED
                            } else {
                                crate::strings::NO_BUCKETS_FOUND
                            };
                            branch = branch.child(
                                item()
                                    .id("add-bucket")
                                    .pl(px(58.))
                                    .text_color(p.blue)
                                    .gap(px(6.))
                                    .text_size(px(12.))
                                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                                    .child(icon("plus", 14., p.blue))
                                    .child(crate::strings::ADD_BUCKET)
                                    .on_click(Self::click(Command::AddBucket(id, region), cx)),
                            );
                        }
                    }
                    group = group.child(branch);
                }
            }
            tree = tree.child(group);
        }
        tree = tree.child(heading(crate::strings::LOCAL_CATALOG)).child(
            row()
                .h(px(31.))
                .pl(px(10.))
                .gap(px(9.))
                .id("tables")
                .tooltip(|w, cx| Tooltip::new(crate::strings::CATALOG_UNAVAILABLE).build(w, cx))
                .child(icon("table-2", 16., p.blue))
                .child(crate::strings::TABLES),
        );
        tree = tree.child(
            item()
                .id("agent-access")
                .child(icon("key-round", 16., p.blue))
                .child(crate::strings::AGENT_ACCESS)
                .on_click(Self::click(Command::Agents, cx)),
        );
        col()
            .w(px(width))
            .flex_none()
            .h_full()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.edge)
            .child(
                row()
                    .h(px(57.))
                    .flex_none()
                    .justify_end()
                    .pr(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, |e, w, _| {
                                if e.click_count == 2 {
                                    w.zoom_window()
                                } else {
                                    w.start_window_move()
                                }
                            }),
                    )
                    .child(self.tool(
                        "panel-left",
                        crate::strings::HIDE_SIDEBAR,
                        Command::Sidebar,
                        cx,
                    )),
            )
            .child(
                div()
                    .id("tree")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.tree_scroll)
                    .child(tree),
            )
            .child(
                row()
                    .h(px(44.))
                    .flex_none()
                    .px(px(12.))
                    .justify_between()
                    .border_t_1()
                    .border_color(p.edge)
                    .child(
                        item()
                            .id("add-account")
                            .px(px(5.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(icon("plus", 16., p.ink))
                            .child(crate::strings::ADD_CLOUD_ACCOUNT)
                            .on_click(Self::click(Command::AddAccount, cx)),
                    )
                    .child(self.tool(
                        if cx.theme().is_dark() { "sun" } else { "moon" },
                        crate::strings::TOGGLE_APPEARANCE,
                        Command::Theme,
                        cx,
                    )),
            )
    }

    pub(super) fn tabs(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let mut strip = row()
            .h(px(57.))
            .flex_none()
            .bg(p.tabs)
            .border_b_1()
            .border_color(p.edge)
            .when(!self.sidebar, |el| {
                el.child(row().pl(px(88.)).pr(px(8.)).child(self.tool(
                    "panel-left",
                    crate::strings::SHOW_SIDEBAR,
                    Command::Sidebar,
                    cx,
                )))
            });
        for (i, tab) in self.browser.tabs.iter().enumerate() {
            let loc = &tab.loc;
            let active = self.browser.active == i;
            let visible = active || self.browser.pair.is_some_and(|pair| pair.contains(&i));
            let text = format!(
                "{} · {}",
                self.browser.account(loc.account).name,
                self.browser.uri(loc)
            );
            strip = strip.child(
                row()
                    .id(("tab", i))
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .pl(px(15.))
                    .pr(px(5.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .relative()
                    .border_r_1()
                    .border_color(p.edge)
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .w_full()
                                .h(px(2.))
                                .bg(p.select),
                        )
                    })
                    .when(visible, |el| el.bg(p.paper))
                    .when(!visible, |el| el.hover(move |s| s.bg(p.hover)))
                    .tooltip(move |w, cx| Tooltip::new(text.clone()).build(w, cx))
                    .child(dot(loc.account))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                label(format!(
                                    "{}  /  {}",
                                    self.browser.account(loc.account).name,
                                    loc.bucket
                                ))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if visible {
                                    p.ink
                                } else {
                                    p.text
                                }),
                            )
                            .child(
                                label(format!("/{}", loc.prefix))
                                    .text_size(px(11.5))
                                    .text_color(p.quiet),
                            ),
                    )
                    .when(active, |el| {
                        el.child(self.tool("x", crate::strings::CLOSE_TAB, Command::Close(i), cx))
                    })
                    .on_click(Self::click(Command::Focus(i), cx)),
            );
        }
        strip.child(center().w(px(45.)).flex_none().child(self.tool(
            "plus",
            crate::strings::NEW_TAB,
            Command::New,
            cx,
        )))
    }
}
