mod agents;
mod catalog;
mod chrome;
mod cloud;
#[cfg(feature = "measure")]
mod measure;
mod settings;
use crate::regions::{Network, ProviderRegions, Region};
mod inspector;
mod pane;
#[cfg(feature = "parquet")]
mod preview;
mod start;
mod style;

use crate::{
    browser::{AccountId, Browser, Column, Location, Provider},
    listing::Listing,
};
use gpui_kit::{
    component::{
        ActiveTheme, ThemeMode,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    prelude::*,
    *,
};
use std::collections::{HashMap, HashSet};
use style::*;

#[derive(Clone, PartialEq)]
enum Edit {
    Path,
    Filter,
    Agents,
    Catalog(catalog::Form),
    Account(Option<AccountId>, Provider),
    Bucket(AccountId, Region),
    Network(AccountId, Region),
}

impl Edit {
    fn modal(&self) -> bool {
        !matches!(self, Self::Path | Self::Filter)
    }
}

struct Editor {
    mode: Edit,
    field: Entity<InputState>,
    regions: Vec<Region>,
    compatible: Option<settings::CompatibleFields>,
    network: Network,
    discover: bool,
    error: Option<String>,
    preview_access: bool,
    credentials: Option<settings::CredentialFields>,
    saved_key: Option<Result<String, String>>,
    prefix: Option<Entity<InputState>>,
    _events: Subscription,
}

pub struct Workspace {
    browser: Browser,
    focus: FocusHandle,
    sidebar: bool,
    inspector: bool,
    collapsed: HashSet<AccountId>,
    folded_regions: HashSet<(AccountId, Region)>,
    tree_scroll: ScrollHandle,
    colors: Palette,
    editor: Option<Editor>,
    details: bool,
    cloud: Option<rummio_core::Client>,
    load_error: Option<String>,
    saving: bool,
    catalog: Vec<rummio_core::catalog::Entry>,
    closed_groups: HashSet<rummio_core::catalog::Node>,
    grants: Vec<rummio_core::agent::Grant>,
    notice: Option<String>,
    next_request: u64,
    discovery: HashMap<AccountId, cloud::Discovery>,
    pending_favorites: HashSet<Location>,
    properties: Option<cloud::Inspection>,
    #[cfg(feature = "parquet")]
    preview: Option<preview::Panel>,
}

#[derive(Clone)]
enum Command {
    Focus(usize),
    Close(usize),
    New,
    RetryLoad,
    AddAccount,
    Agents,
    Catalog(catalog::Form),
    OpenTable(rummio_core::catalog::Node),
    ManageAccount(AccountId),
    Discover(AccountId),
    Properties,
    #[cfg(feature = "parquet")]
    Preview,
    #[cfg(feature = "parquet")]
    Detect,
    More,
    Dismiss,
    AddBucket(AccountId, Region),
    RegionSettings(AccountId, Region),
    Fold(AccountId, Region),
    Open(Location),
    Toggle(AccountId),
    Theme,
    Sidebar,
    Inspector,
    Split,
    Favorite(usize),
    History(usize, bool),
    Refresh(usize),
    BeginEdit(usize, Edit),
    Sort(usize, Column),
    Navigate(usize, Location),
    Copy(String),
    Details,
    Cancel,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        #[cfg(feature = "measure")]
        let measure = std::env::args().any(|s| s == "--measure");
        #[cfg(not(feature = "measure"))]
        let measure = false;
        if !measure {
            Self::initialize(cx);
        }
        #[cfg(feature = "measure")]
        if measure {
            Self::measure(window, cx);
        }
        Self {
            browser: Browser::default(),
            focus,
            sidebar: true,
            inspector: true,
            collapsed: HashSet::new(),
            folded_regions: HashSet::new(),
            tree_scroll: ScrollHandle::new(),
            colors: Palette::new(cx.theme().is_dark()),
            editor: None,
            details: false,
            cloud: None,
            load_error: None,
            saving: false,
            grants: vec![],
            catalog: vec![],
            closed_groups: HashSet::new(),
            notice: None,
            next_request: 0,
            discovery: Default::default(),
            pending_favorites: Default::default(),
            properties: None,
            #[cfg(feature = "parquet")]
            preview: None,
        }
    }

    fn edit(&mut self, mode: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let mut regions = vec![];
        let mut compatible = None;
        let mut network = Network::Public;
        let mut discover = true;
        let (value, hint) = match mode.clone() {
            Edit::Catalog(form) => (self.catalog_value(form), "group/name"),
            Edit::Agents => (String::new(), crate::strings::AGENT_NAME),
            Edit::Filter | Edit::Path => {
                let Some(tab) = self.browser.current() else {
                    return;
                };
                if mode == Edit::Filter {
                    (tab.filter.clone(), crate::strings::FILTER_THIS_FOLDER)
                } else {
                    (self.browser.uri(&tab.loc), crate::strings::PATH_HINT)
                }
            }
            Edit::Account(existing, provider) => {
                let name = if let Some(id) = existing {
                    let account = self.browser.account(id);
                    if let Some(config) = account.compatible_region() {
                        compatible = Some(settings::CompatibleFields::new(
                            &config.custom_endpoint,
                            config.region.code(),
                            window,
                            cx,
                        ));
                        discover = config.discover;
                    } else {
                        regions = account
                            .regions
                            .iter()
                            .filter(|c| c.enabled)
                            .map(|c| c.region.clone())
                            .collect();
                    }
                    account.name.clone()
                } else {
                    regions.push(provider.regions()[0].clone());
                    String::new()
                };
                (name, crate::strings::NAME_HINT)
            }
            Edit::Bucket(..) => (String::new(), crate::strings::BUCKET_HINT),
            Edit::Network(id, region) => {
                let config = self
                    .browser
                    .account(id)
                    .config(region)
                    .expect("configured region");
                network = config.network;
                discover = config.discover;
                (
                    config.custom_endpoint.clone(),
                    crate::strings::ENDPOINT_HINT,
                )
            }
        };
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(value)
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            let Some(editor) = &mut this.editor else {
                return;
            };

            match event {
                InputEvent::Change => {
                    editor.error = None;
                    if editor.mode == Edit::Filter
                        && let Some(tab) = this.browser.current_mut()
                    {
                        tab.filter(field.read(cx).value().to_string());
                    }
                }
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => return,
            }
            cx.notify();
        });
        if !matches!(mode, Edit::Network(..)) || network == Network::Custom {
            field.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
        let credentials = matches!(mode, Edit::Account(None, _))
            .then(|| settings::CredentialFields::new(String::new(), window, cx));
        if let Edit::Account(Some(id), _) = mode {
            self.load_access_key_id(id, field.entity_id(), cx);
        }
        self.editor = Some(Editor {
            preview_access: false,
            credentials,
            saved_key: None,
            prefix: matches!(mode, Edit::Bucket(..))
                .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("e.g. data/2026/"))),
            mode,
            field,
            regions,
            compatible,
            network,
            discover,
            error: None,
            _events: events,
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let result = match editor.mode {
            Edit::Filter => Ok(()),
            Edit::Catalog(form) => self.save_catalog(form, window, cx),
            Edit::Agents => self.create_grant(window, cx),
            Edit::Path => self
                .browser
                .go(&editor.field.read(cx).value())
                .map_err(str::to_owned),
            _ => self.save_form(window, cx),
        };
        if let Err(error) = result {
            if let Some(editor) = &mut self.editor {
                editor.error = Some(error);
            }
        } else if !self.saving {
            self.editor = None;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn dispatch(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if self.saving {
            return;
        }
        #[cfg(feature = "parquet")]
        if self.preview.is_some() {
            if matches!(cmd, Cancel) {
                self.preview = None;
                cx.notify();
            }
            return;
        }
        if matches!(cmd, Cancel)
            && let Some(tab) = self.browser.current_mut()
        {
            #[cfg(feature = "parquet")]
            if tab.detecting.take().is_some() {
                cx.notify();
                return;
            }
            if self.editor.is_none() && !self.details && tab.request.is_some() {
                tab.loader = None;
                tab.fail(crate::strings::CANCELLED.into());
                cx.notify();
                return;
            }
            if !self.details
                && self.editor.as_ref().is_none_or(|e| e.mode == Edit::Filter)
                && !tab.filter.is_empty()
            {
                tab.filter(String::new());
            }
        }
        self.editor = None;
        self.focus.focus(window, cx);
        self.details = matches!(cmd, Details) && !self.details;
        #[cfg(feature = "parquet")]
        if matches!(cmd, Preview | Catalog(catalog::Form::Register)) && self.data_target().is_none()
        {
            self.detect(Some(cmd), window, cx);
            return;
        }
        let browser = &mut self.browser;
        match cmd {
            Focus(i) => browser.focus(i),
            Close(i) => {
                if browser.tabs.len() <= 1 {
                    window.remove_window()
                } else {
                    browser.close(i)
                }
            }
            New => {
                if let Some(tab) = browser.current() {
                    browser.add(tab.loc.clone());
                }
            }
            Catalog(form) => self.edit(Edit::Catalog(form), window, cx),
            OpenTable(id) => self.open_table(id, cx),
            Agents => {
                self.edit(Edit::Agents, window, cx);
                self.load_grants(cx);
            }
            RetryLoad => {
                self.load_error = None;
                Self::initialize(cx);
            }
            AddAccount => {
                if self.cloud.is_some() {
                    self.edit(Edit::Account(None, Provider::Tos), window, cx);
                }
            }
            Discover(id) => self.discover(id, cx),
            Properties => self.inspect(cx),
            #[cfg(feature = "parquet")]
            Detect => self.detect(None, window, cx),
            #[cfg(feature = "parquet")]
            Preview => self.show_preview(Default::default(), cx),
            More => {
                if let Some(tab) = browser.current_mut() {
                    tab.advance();
                }
            }
            Dismiss => self.notice = None,
            ManageAccount(id) => {
                let provider = browser.account(id).provider;
                self.edit(Edit::Account(Some(id), provider), window, cx);
            }
            AddBucket(id, region) => self.edit(Edit::Bucket(id, region), window, cx),
            RegionSettings(id, region) => self.edit(Edit::Network(id, region), window, cx),
            Fold(id, region) => {
                if !self.folded_regions.remove(&(id, region.clone())) {
                    self.folded_regions.insert((id, region));
                }
            }
            Open(loc) => browser.open(loc),
            Toggle(a) => {
                if !self.collapsed.remove(&a) {
                    self.collapsed.insert(a);
                }
            }
            Theme => {
                let mode = if cx.theme().is_dark() {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                gpui_kit::component::Theme::change(mode, Some(window), cx);
            }
            Sidebar => self.sidebar ^= true,
            Inspector => self.inspector ^= true,
            Split => {
                browser.split();
                if browser.pair.is_some() && window.viewport_size().width <= px(1280.) {
                    self.inspector = false;
                }
            }
            Favorite(i) => {
                browser.focus(i);
                self.toggle_favorite(cx);
            }
            History(i, next) => {
                browser.focus(i);
                browser.tabs[i].history(next);
            }
            Refresh(i) => {
                browser.focus(i);
                browser.tabs[i].refresh();
            }
            Sort(i, col) => {
                browser.focus(i);
                browser.tabs[i].sort_by(col);
            }
            BeginEdit(i, mode) => {
                browser.focus(i);
                self.edit(mode, window, cx);
            }
            Navigate(i, loc) => {
                browser.focus(i);
                browser.tabs[i].navigate(loc);
            }
            Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Details | Cancel => {}
        }
        cx.notify();
    }

    fn enter(&mut self) {
        let Some(tab) = self.browser.current_mut() else {
            return;
        };
        if let Some(entry) = tab.selected.as_ref() {
            if entry.folder() {
                let mut loc = tab.loc.clone();
                loc.prefix.push_str(&entry.name);
                tab.navigate(loc);
            } else {
                self.inspector = true;
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.browser.active;
        let key = event.keystroke.key.as_str();
        #[cfg(feature = "parquet")]
        if self.preview.is_some() {
            if key == "escape" {
                self.preview = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.editor.as_ref().is_some_and(|e| e.mode.modal()) && key != "escape" {
            if key == "enter" && self.focus.is_focused(window) {
                self.submit(window, cx);
            }
            return;
        }
        let cmd = if key == "escape" {
            Command::Cancel
        } else if event.keystroke.modifiers.platform {
            match key {
                "n" => Command::AddAccount,
                "w" => Command::Close(i),
                _ if self.browser.tabs.is_empty() => return,
                "d" => Command::Split,
                "i" => Command::Inspector,
                "r" => Command::Refresh(i),
                "l" => Command::BeginEdit(i, Edit::Path),
                "f" => Command::BeginEdit(i, Edit::Filter),
                "t" => Command::New,
                "[" => Command::History(i, false),
                "]" => Command::History(i, true),
                _ => return,
            }
        } else if self.editor.is_none() {
            let Some(tab) = self.browser.current_mut() else {
                return;
            };
            match key {
                "up" => tab.step(-1),
                "down" => tab.step(1),
                "enter" => self.enter(),
                _ => return,
            }
            cx.notify();
            return;
        } else {
            return;
        };
        cx.stop_propagation();
        self.dispatch(cmd, window, cx);
    }

    fn click(
        cmd: Command,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.dispatch(cmd.clone(), window, cx);
        })
    }

    fn tool(
        &self,
        name: &'static str,
        title: &'static str,
        cmd: Command,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        let active = match &cmd {
            Command::Inspector => self.inspector && name != "x",
            Command::Split => self.browser.pair.is_some(),
            _ => false,
        };
        let starred = match &cmd {
            Command::Favorite(i) => self.browser.favorites.contains(&self.browser.tabs[*i].loc),
            _ => false,
        };
        let color = if starred {
            rgb(0xefa01a)
        } else if active {
            p.blue
        } else {
            p.text
        };
        center()
            .id(title)
            .size(px(29.))
            .flex_none()
            .rounded(px(6.))
            .cursor_pointer()
            .when(active, |el| el.bg(p.tint))
            .hover(move |s| s.bg(p.hover))
            .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
            .child(icon(name, 16., color))
            .on_click(Self::click(cmd, cx))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load_visible(cx);
        #[cfg(feature = "parquet")]
        for (index, tab) in self.browser.tabs.iter_mut().enumerate() {
            if tab
                .detecting
                .as_ref()
                .is_some_and(|d| index != self.browser.active || d.name != tab.selected_name())
            {
                tab.detecting = None;
            }
        }
        if self
            .properties
            .as_ref()
            .is_some_and(|p| Some(&p.target) != self.inspection_target().as_ref())
        {
            self.properties = None;
        }
        self.colors = Palette::new(cx.theme().is_dark());
        let p = self.colors;
        let width = f32::from(window.viewport_size().width);
        let show_sidebar = self.sidebar && !self.browser.accounts.is_empty();
        let side = if !show_sidebar {
            0.
        } else if width <= 1280. {
            226.
        } else {
            244.
        };
        let content = if let Some(tab) = self.browser.current() {
            let info = if !self.inspector {
                0.
            } else if width <= 1280. {
                245.
            } else {
                266.
            };
            let pane_width =
                (width - side - info) / if self.browser.pair.is_some() { 2. } else { 1. };
            let panes = if let Some([left, right]) = self.browser.pair {
                row()
                    .child(self.pane(left, pane_width, false, cx))
                    .child(self.pane(right, pane_width, true, cx))
            } else {
                row().child(self.pane(self.browser.active, pane_width, true, cx))
            };
            col()
                .flex_1()
                .h_full()
                .min_w_0()
                .child(self.tabs(cx))
                .child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .child(panes.flex_1().min_w_0().h_full())
                        .when(self.inspector, |el| el.child(self.inspector(tab, info, cx))),
                )
                .child(self.footer(tab, cx))
        } else {
            self.start(cx)
        };
        #[cfg(feature = "parquet")]
        let overlay = self
            .preview
            .as_ref()
            .map(|panel| self.preview_panel(panel, cx));
        #[cfg(not(feature = "parquet"))]
        let overlay = None::<Div>;
        row()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(p.ink)
            .bg(p.paper)
            .when(show_sidebar, |el| el.child(self.sidebar(side, cx)))
            .child(content)
            .when_some(self.notice.clone(), |el, error| {
                el.child(
                    row()
                        .absolute()
                        .bottom(px(40.))
                        .left(px(18.))
                        .p(px(9.))
                        .rounded(px(6.))
                        .bg(p.paper)
                        .shadow_md()
                        .child(label(error))
                        .child(self.tool("x", crate::strings::CLOSE, Command::Dismiss, cx)),
                )
            })
            .when_some(self.editor.as_ref().filter(|e| e.mode.modal()), |el, e| {
                el.child(self.dialog(e, cx))
            })
            .when_some(overlay, |el, panel| el.child(panel))
    }
}
