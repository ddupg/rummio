use super::*;
use crate::strings;
use std::sync::{Arc, LazyLock};

impl Workspace {
    pub(super) fn start(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let has_accounts = !self.browser.accounts.is_empty();
        let bar = row()
            .h(px(57.))
            .flex_none()
            .pl(px(88.))
            .pr(px(16.))
            .when(has_accounts && !self.sidebar, |el| {
                el.child(self.tool("panel-left", strings::SHOW_SIDEBAR, Command::Sidebar, cx))
            })
            .child(title_drag_area())
            .when(!has_accounts, |el| {
                el.child(self.tool(
                    if cx.theme().is_dark() { "sun" } else { "moon" },
                    strings::TOGGLE_APPEARANCE,
                    Command::Theme,
                    cx,
                ))
            });

        let title = |text| {
            label(text)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(25.))
                .line_height(px(33.))
        };
        let hint = |text| label(text).text_size(px(14.)).text_color(p.text);
        let action = |name, caption: &'static str, command| {
            center()
                .id("start-action")
                .mt(px(14.))
                .px(px(18.))
                .h(px(38.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .bg(p.select)
                .text_color(white())
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.opacity(0.88))
                .child(icon(name, 16., rgb(0xffffff)))
                .child(caption)
                .on_click(Self::click(command, cx))
        };
        let body = col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .pb(px(57.));
        let body = if let Some(message) = &self.load_error {
            body.child(icon("circle-alert", 40., p.quiet))
                .child(title("Could not load accounts"))
                .child(label(message.clone()).max_w(px(530.)).text_color(p.text))
                .child(action("refresh-cw", strings::RETRY, Command::RetryLoad))
        } else if self.cloud.is_none() {
            body.child(hint("Loading accounts…"))
        } else if !has_accounts {
            static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    include_bytes!("../../assets/brand/dock.svg").to_vec(),
                ))
            });
            body.child(img(LOGO.clone()).size(px(104.)))
                .child(title("Welcome to Rummio"))
                .child(hint(
                    "Connect Volcengine TOS, Amazon S3 or S3-compatible storage.",
                ))
                .child(action(
                    "plus",
                    strings::ADD_CLOUD_ACCOUNT,
                    Command::AddAccount,
                ))
                .child(
                    row()
                        .mt(px(6.))
                        .gap(px(5.))
                        .text_size(px(12.))
                        .text_color(p.quiet)
                        .child(icon("lock-keyhole", 13., p.quiet))
                        .child("Rummio stores your account settings on this Mac."),
                )
        } else if !self.sidebar {
            body.child(icon("database", 40., p.blue))
                .child(title("Open a bucket"))
                .child(action(
                    "panel-left",
                    strings::SHOW_SIDEBAR,
                    Command::Sidebar,
                ))
        } else {
            let loading = self
                .discovery
                .values()
                .any(|d| matches!(d, cloud::Discovery::Loading));
            let failed = self
                .discovery
                .values()
                .any(|d| matches!(d, cloud::Discovery::Failed(_)));
            let mut regions = self
                .browser
                .accounts
                .iter()
                .enumerate()
                .flat_map(|(i, account)| {
                    account
                        .regions
                        .iter()
                        .filter(|r| r.enabled)
                        .map(move |r| (AccountId(i), r.region.clone()))
                });
            let first = regions.next();
            let body = body
                .child(icon(
                    if loading { "loader" } else { "database" },
                    40.,
                    p.blue,
                ))
                .child(title(if loading {
                    "Looking for buckets…"
                } else if failed {
                    strings::DISCOVERY_FAILED
                } else {
                    "Open a bucket"
                }));
            if let Some((id, region)) = first
                && regions.next().is_none()
            {
                body.child(hint(
                    "Enter an existing bucket name and an optional starting prefix.",
                ))
                .child(action(
                    "plus",
                    strings::ADD_BUCKET,
                    Command::AddBucket(id, region.clone()),
                ))
                .child(
                    label(format!(
                        "{} · {}",
                        self.browser.account(id).name,
                        region.name()
                    ))
                    .max_w(px(480.))
                    .text_color(p.quiet),
                )
            } else {
                body.child(hint(
                    "Click + next to a region in the sidebar to add an existing bucket.",
                ))
            }
        };
        col().flex_1().h_full().min_w_0().child(bar).child(body)
    }
}
