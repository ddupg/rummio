mod assets;
mod browser;
mod listing;
mod regions;
mod strings;
mod ui;

use gpui_kit::{prelude::*, *};
use ui::Workspace;

gpui_kit::actions!(rummio, [Quit]);

fn main() {
    let mut args = std::env::args();
    let executable = args.next().unwrap_or_default();
    let mode = args.next();
    if mode.as_deref() == Some("--mcp")
        || std::path::Path::new(&executable).file_name() == Some("rummio-mcp".as_ref())
    {
        if let Err(message) = rummio_mcp::run() {
            eprintln!("{message}");
            std::process::exit(1);
        }
        return;
    }
    if mode.as_deref() == Some("--import-keychain-accounts") {
        match rummio_core::State::local()
            .and_then(|state| state.import_keychain_accounts(&args.collect::<Vec<_>>()))
        {
            Ok(count) => println!("Imported {count} account(s)."),
            Err(error) => {
                eprintln!("Import failed. {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("create storage runtime");
    let _guard = runtime.enter();
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus([
                Menu::new("Rummio").items([MenuItem::action(crate::strings::QUIT_RUMMIO, Quit)])
            ]);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let mut size = size(px(1380.), px(836.));
            if let Some(display) = cx.primary_display() {
                let available = display.visible_bounds().size;
                size.width = size.width.min(available.width - px(40.));
                size.height = size.height.min(available.height - px(32.));
            }
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
                window_min_size: Some(gpui_kit::size(px(900.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Rummio".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(20.), px(22.))),
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.activate(true);
                cx.new(|cx| Workspace::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
