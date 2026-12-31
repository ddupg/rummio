use super::*;
use crate::{browser::CloudAccount, strings};
use gpui_kit::component::scroll::ScrollableElement;
use rummio_core::default_endpoint;

struct Choice {
    region: Region,
    enabled: bool,
    endpoint: Option<Entity<InputState>>,
}

impl Choice {
    fn new(region: Region) -> Self {
        Self {
            region,
            enabled: false,
            endpoint: None,
        }
    }

    fn matches(&self, query: &str) -> bool {
        self.region.code().to_ascii_lowercase().contains(query)
            || self.region.name().to_lowercase().contains(query)
    }
}

pub(super) struct RegionPicker {
    provider: Provider,
    choices: Vec<Choice>,
    query: Entity<InputState>,
    scroll: ScrollHandle,
    _events: Vec<Subscription>,
}

impl RegionPicker {
    pub(super) fn new(
        provider: Provider,
        account: Option<&CloudAccount>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(strings::REGION_SEARCH));
        let events = cx.subscribe_in(&query, window, |this, input, event, window, cx| {
            if this.saving {
                return;
            }
            if let Some(editor) = &mut this.editor
                && let Some(settings::Connection::Regions(picker)) = &mut editor.connection
                && picker.query == *input
            {
                match event {
                    InputEvent::Change => {
                        editor.error = None;
                        picker.scroll.set_offset(point(px(0.), px(0.)));
                    }
                    InputEvent::PressEnter { .. } => {
                        let q = picker.filter(cx);
                        if let Some(region) = picker.exact(&q).or_else(|| picker.new_region(&q)) {
                            picker.enable(region, window, cx);
                        }
                    }
                    _ => return,
                }
                cx.notify();
            }
        });
        let mut events = vec![events];
        let presets = rummio_core::suggested_regions(provider);
        let mut choices = vec![];
        let mut seen = HashSet::new();
        if let Some(account) = account {
            for config in &account.regions {
                seen.insert(config.region.clone());
                let mut choice = Choice::new(config.region.clone());
                choice.enabled = config.enabled;
                if config.enabled
                    || config.endpoint != default_endpoint(provider, config.region.code())
                {
                    choice.endpoint = Some(Self::field(
                        config.endpoint.clone(),
                        &mut events,
                        window,
                        cx,
                    ));
                }
                choices.push(choice);
            }
            choices.sort_by_key(|c| !c.enabled);
        }
        for hint in presets {
            let region = Region::from(hint);
            if seen.insert(region.clone()) {
                choices.push(Choice::new(region));
            }
        }
        let mut picker = Self {
            provider,
            choices,
            query,
            scroll: ScrollHandle::new(),
            _events: events,
        };
        if account.is_none()
            && let Some(first) = presets.first()
        {
            picker.enable(Region::from(first), window, cx);
        }
        picker
    }

    fn field(
        host: String,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx).default_value(host));
        events.push(cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(editor) = &mut this.editor {
                    editor.error = None;
                }
                cx.notify();
            }
        }));
        field
    }

    fn filter(&self, cx: &App) -> String {
        self.query.read(cx).value().trim().to_lowercase()
    }

    fn exact(&self, query: &str) -> Option<Region> {
        self.choices
            .iter()
            .find(|c| {
                c.region.code().eq_ignore_ascii_case(query)
                    || c.region.name().to_lowercase() == query
            })
            .map(|c| c.region.clone())
    }

    fn new_region(&self, query: &str) -> Option<Region> {
        (rummio_core::valid_region_code(query, false) && self.exact(query).is_none())
            .then(|| self.provider.resolve(query))
    }

    fn enable(&mut self, region: Region, window: &mut Window, cx: &mut Context<Workspace>) {
        let index = self.choices.iter().position(|c| c.region == region);
        let mut choice = index
            .map(|i| self.choices.remove(i))
            .unwrap_or_else(|| Choice::new(region));
        choice.enabled = true;
        choice.endpoint.get_or_insert_with(|| {
            let host = default_endpoint(self.provider, choice.region.code());
            Self::field(host, &mut self._events, window, cx)
        });
        self.choices.insert(0, choice);
        self.scroll.set_offset(point(px(0.), px(0.)));
        if !self.filter(cx).is_empty() {
            self.query
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    pub(super) fn save(
        &self,
        draft: &mut Browser,
        existing: Option<AccountId>,
        name: &str,
        cx: &App,
    ) -> Result<AccountId, String> {
        let regions: Vec<_> = self
            .choices
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.region.clone())
            .collect();
        let id = draft.save_account(existing, self.provider, name, &regions)?;
        for choice in self.choices.iter().filter(|c| c.enabled) {
            let value = choice
                .endpoint
                .as_ref()
                .expect("enabled region has an endpoint")
                .read(cx)
                .value();
            draft
                .save_endpoint(id, &choice.region, &value, None)
                .map_err(|e| format!("{} — {e}", choice.region.code()))?;
        }
        Ok(id)
    }
}

impl Workspace {
    pub(super) fn endpoint_input(
        &self,
        provider: Provider,
        region: &Region,
        field: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let host = default_endpoint(provider, region.code());
        let changed = host.as_str() != field.read(cx).value().as_str();
        let field = field.clone();
        let input = Input::new(&field).aria_label(strings::ENDPOINT);
        col()
            .gap(px(4.))
            .child(
                row()
                    .justify_between()
                    .child(
                        label(strings::ENDPOINT)
                            .text_size(px(12.))
                            .text_color(p.text),
                    )
                    .when(changed, |el| {
                        let reset = field.clone();
                        el.child(
                            label("Use default")
                                .id("default-endpoint")
                                .text_color(p.blue)
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    reset.update(cx, |input, cx| {
                                        input.set_value(host.clone(), window, cx)
                                    });
                                    if let Some(editor) = &mut this.editor {
                                        editor.error = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id("endpoint-address")
                    .child(input)
                    .tooltip(move |w, cx| {
                        let address = rummio_core::https_endpoint(&field.read(cx).value())
                            .unwrap_or_else(|_| strings::INVALID_HTTPS_ENDPOINT.into());
                        Tooltip::new(address).build(w, cx)
                    }),
            )
    }

    fn toggle_region(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(editor) = &mut self.editor
            && let Some(settings::Connection::Regions(picker)) = &mut editor.connection
        {
            if let Some(choice) = picker
                .choices
                .iter_mut()
                .find(|c| c.enabled && c.region == region)
            {
                choice.enabled = false;
            } else {
                picker.enable(region, window, cx);
            }
            editor.error = None;
            cx.notify();
        }
    }

    pub(super) fn account_regions(&self, picker: &RegionPicker, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let query = picker.filter(cx);
        let count = picker.choices.iter().filter(|c| c.enabled).count();
        let mut rows = col().gap(px(4.));
        let mut matched = false;
        for choice in picker.choices.iter().filter(|c| c.matches(&query)) {
            matched = true;
            let region = choice.region.clone();
            let selected = choice.enabled;
            let mut item = col()
                .id(SharedString::from(region.code().to_owned()))
                .flex_none()
                .rounded(px(7.))
                .when(selected, |el| el.bg(p.tint))
                .when(!selected, |el| el.hover(move |s| s.bg(p.wash)));
            let code = region.code().to_owned();
            let toggle = row()
                .id("toggle")
                .h(px(35.))
                .gap(px(8.))
                .px(px(9.))
                .cursor_pointer()
                .child(self.checkbox(selected))
                .child(label(region.name()).font_weight(FontWeight::MEDIUM))
                .when(matches!(region, Region::Preset { .. }), |el| {
                    el.child(label(code).text_color(p.quiet).text_size(px(12.)))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_region(region.clone(), window, cx)
                }));
            item = item.child(toggle);
            if selected && let Some(endpoint) = &choice.endpoint {
                item = item.child(div().px(px(9.)).pb(px(9.)).child(self.endpoint_input(
                    picker.provider,
                    &choice.region,
                    endpoint,
                    cx,
                )));
            }
            rows = rows.child(item);
        }
        if let Some(new) = picker.new_region(&query) {
            let host = default_endpoint(picker.provider, new.code());
            rows = rows.child(
                row()
                    .id("add-region")
                    .px(px(9.))
                    .py(px(8.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.wash))
                    .child(icon("plus", 15., p.blue))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(label(format!("Add {query}")).text_color(p.blue))
                            .child(label(host).text_color(p.quiet).text_size(px(12.))),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_region(new.clone(), window, cx)
                    })),
            );
        } else if !matched {
            rows = rows.child(
                div()
                    .text_color(p.quiet)
                    .text_size(px(12.))
                    .child(strings::INVALID_REGION),
            );
        }
        col()
            .gap(px(8.))
            .child(
                row()
                    .justify_between()
                    .child(label(strings::ENABLED_REGIONS).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        label(format!("{count} selected"))
                            .text_color(p.quiet)
                            .text_size(px(12.)),
                    ),
            )
            .child(
                Input::new(&picker.query)
                    .aria_label(strings::REGION_SEARCH)
                    .cleanable(true),
            )
            .child(
                div()
                    .h(px(224.))
                    .id(("region-list", picker.provider as usize))
                    .overflow_y_scroll()
                    .track_scroll(&picker.scroll)
                    .child(rows)
                    .vertical_scrollbar(&picker.scroll),
            )
    }
}
