use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};
use std::borrow::Cow;

// GPUI's component bundle plus the additional icons used by the browser.
icon_assets!(
    BrowserIcons,
    [
        Activity,
        ArrowUpRight,
        Cloud,
        Columns2,
        Command,
        Database,
        KeyRound,
        LockKeyhole,
        Package,
        SlidersHorizontal,
        Table,
        X
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match BrowserIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(BrowserIcons.list(path)?);
        Ok(paths)
    }
}
