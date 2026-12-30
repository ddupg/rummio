use crate::browser::AccountId;
use gpui_kit::{prelude::*, *};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: Rgba,
    pub wash: Rgba,
    pub edge: Rgba,
    pub ink: Rgba,
    pub text: Rgba,
    pub quiet: Rgba,
    pub hover: Rgba,
    pub sidebar: Rgba,
    pub tabs: Rgba,
    pub tint: Rgba,
    pub blue: Rgba,
    pub select: Rgba,
    pub band: Rgba,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let color = |a, b| rgb(if dark { b } else { a });
        Self {
            paper: color(0xffffff, 0x1b2027),
            wash: color(0xf6f8fa, 0x20262d),
            edge: color(0xdfe4eb, 0x363d46),
            ink: color(0x1a2632, 0xecf2fb),
            text: color(0x4e5c6e, 0xb5bfce),
            quiet: color(0x68788b, 0xa1afbd),
            hover: rgba(if dark { 0xb9dfff15 } else { 0x697d9918 }),
            sidebar: color(0xe6f0f5, 0x1d252e),
            tabs: color(0xeff3f7, 0x252d36),
            tint: color(0xd9ebff, 0x184572),
            blue: color(0x096bd6, 0x77b7ff),
            select: color(0x1477e8, 0x135fbe),
            band: color(0xf6f8fb, 0x20262e),
        }
    }
}

pub fn accent(account: AccountId) -> Rgba {
    rgb(match account {
        AccountId::DEV => 0x237cf3,
        AccountId::PRODUCTION => 0x9762e7,
        AccountId::ARCHIVE => 0xdd8519,
        AccountId(i) => [0x139d87, 0xcc627e, 0x5475bd, 0xad794f][(i - 3) % 4],
    })
}

pub fn dot(account: AccountId) -> Div {
    div()
        .flex_none()
        .size(px(8.))
        .rounded_full()
        .bg(accent(account))
}

pub fn row() -> Div {
    div().flex().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn center() -> Div {
    row().justify_center()
}
pub fn label(text: impl Into<SharedString>) -> Div {
    div().truncate().child(text.into())
}

pub fn icon(name: &'static str, width: f32, color: Rgba) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .flex_none()
        .size(px(width))
        .text_color(color)
}

// Rasterize each vector once at the inspector resolution for both sizes.
pub fn glyph(kind: &str, large: bool) -> impl IntoElement {
    static ICONS: LazyLock<[Arc<Image>; 8]> = LazyLock::new(|| {
        [
            vector(
                r##"<defs><linearGradient id="face" x2="0" y2="1"><stop stop-color="#7dd1ff"/><stop offset="1" stop-color="#37a1f7"/></linearGradient></defs>
        <path fill="#278df1" d="M1 6Q1 4 3 4H9L12 6.5H21Q23 6.5 23 9V18H1Z"/>
        <rect x="2" y="8" width="20" height="10" fill="#dbf2ff" rx="1"/>
        <rect x="1" y="9" width="22" height="11.5" rx="2" fill="url(#face)"/>"##,
            ),
            vector(
                r##"<path fill="#6746d4" d="m1 16 11 6 11-6-11-6Z"/>
        <path fill="#9274fc" stroke="#fff" stroke-width=".75" d="m1 12 11 6 11-6-11-6Z"/>
        <path fill="#af92ff" stroke="#fff" stroke-width=".75" d="m1 8 11 6 11-6-11-6Z"/>"##,
            ),
            document("#0cad87", "M6.6 10h3v8h-3zm4-2h3v10h-3zm4 4h3v6h-3z", true),
            document(
                "#e18620",
                "M10.4 8q-3 0-3 3Q7.4 13 6 13q1.4 0 1.4 2 0 3 3 3M13.6 8q3 0 3 3 0 2 1.4 2-1.4 0-1.4 2 0 3-3 3",
                false,
            ),
            document("#3186e1", "M6 9h12v9H6ZM6 13h12m-8-4v9", false),
            document("#eb557f", "M9 8v10l8-5z", true),
            document("#73849d", "M7 10h10M7 14h10M7 18h6", false),
            document("#148cbe", "M5 14l5-6 3 3 2-1 4 4zm1 2h12l-7 4z", true),
        ]
    });
    let i = match kind {
        crate::strings::FOLDER => 0,
        "Lance" => 1,
        "Iceberg" => 7,
        "Parquet" => 2,
        "JSON" => 3,
        "CSV" => 4,
        "MP4" => 5,
        _ => 6,
    };
    img(ICONS[i].clone())
        .size(px(if large { 94. } else { 21. }))
        .flex_none()
}

fn vector(paths: &str) -> Arc<Image> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="188" height="188" viewBox="0 0 24 24">{paths}</svg>"#
    );
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
}

fn document(color: &str, sign: &str, filled: bool) -> Arc<Image> {
    let paint = if filled {
        r#"fill="white""#
    } else {
        r#"fill="none" stroke="white""#
    };
    vector(&format!(
        r##"<defs><linearGradient id="gloss" x2=".3" y2="1">
        <stop stop-color="white" stop-opacity=".3"/><stop offset=".55" stop-color="white" stop-opacity="0"/>
        <stop offset="1" stop-opacity=".13"/></linearGradient></defs>
        <path fill="{color}" d="M3 4Q3 1 6 1H15L21 7V20Q21 23 18 23H6Q3 23 3 20Z"/>
        <path fill="url(#gloss)" d="M3 4Q3 1 6 1H15L21 7V20Q21 23 18 23H6Q3 23 3 20Z"/>
        <path fill="#fff" fill-opacity=".63" d="M15 1L21 7H17Q15 7 15 5Z"/>
        <path d="{sign}" {paint} stroke-width="1.5" stroke-linejoin="round" stroke-linecap="round"/>"##
    ))
}
