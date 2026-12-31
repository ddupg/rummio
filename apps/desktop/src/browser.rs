use crate::listing::{Entry, Listing};
use crate::regions::{Bucket, Region, RegionConfig};
use gpui_kit::{ScrollStrategy, UniformListScrollHandle};

pub use rummio_core::Provider;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccountId(pub usize);

#[derive(Debug, Clone)]
pub struct CloudAccount {
    pub id: String,
    pub revision: i64,
    pub name: String,
    pub provider: Provider,
    pub s3_compatible: bool,
    pub regions: Vec<RegionConfig>,
    pub buckets: Vec<Bucket>,
}

impl CloudAccount {
    fn new(name: &str, provider: Provider, regions: &[Region]) -> Self {
        let account = rummio_core::Account::new(name.into(), provider);
        Self {
            id: account.id,
            revision: account.revision,
            name: account.name,
            provider,
            s3_compatible: false,
            regions: regions
                .iter()
                .cloned()
                .map(|r| RegionConfig::new(provider, r))
                .collect(),
            buckets: vec![],
        }
    }

    pub fn compatible_region(&self) -> Option<&RegionConfig> {
        match self.regions.as_slice() {
            [config] if self.s3_compatible => Some(config),
            _ => None,
        }
    }

    pub fn visible_buckets(&self, config: &RegionConfig) -> impl Iterator<Item = &Bucket> {
        let (region, enabled, discover) = (config.region.clone(), config.enabled, config.discover);
        self.buckets
            .iter()
            .filter(move |b| enabled && b.region == region && (b.manual || discover))
    }

    pub fn bucket_region(&self, name: &str) -> Option<Region> {
        self.buckets
            .iter()
            .find(|b| b.name == name)
            .map(|b| b.region.clone())
    }

    pub fn config(&self, region: Region) -> Option<&RegionConfig> {
        self.regions.iter().find(|c| c.region == region)
    }

    pub fn remember_bucket(&mut self, name: &str, region: Region) -> Result<(), &'static str> {
        if !self.config(region.clone()).is_some_and(|c| c.enabled) {
            return Err(crate::strings::REGION_DISABLED);
        }
        if let Some(bucket) = self.buckets.iter_mut().find(|b| b.name == name) {
            if bucket.region != region {
                return Err(crate::strings::BUCKET_REGION_MISMATCH);
            }
            bucket.manual = true;
        } else {
            self.buckets.push(Bucket {
                name: name.into(),
                region,
                manual: true,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    pub account: AccountId,
    pub bucket: String,
    pub prefix: String,
}

impl Location {
    pub fn new(account: AccountId, bucket: &str, prefix: &str) -> Self {
        Self {
            account,
            bucket: bucket.into(),
            prefix: prefix.into(),
        }
    }

    fn valid_bucket(name: &str) -> bool {
        !name.is_empty()
            && !name.contains(['/', '?', ':', '\\', '#'])
            && !name.chars().any(char::is_whitespace)
    }

    pub fn parse(account: AccountId, provider: Provider, uri: &str) -> Option<Self> {
        let path = uri.strip_prefix(provider.scheme()).unwrap_or(uri);
        let (bucket, prefix) = path.split_once('/').unwrap_or((path, ""));
        if !Self::valid_bucket(bucket) {
            return None;
        }
        Some(Self::new(account, bucket, prefix))
    }

    pub fn uri(&self, provider: Provider) -> String {
        format!("{}{}/{}", provider.scheme(), self.bucket, self.prefix)
    }

    pub fn label(&self) -> &str {
        if self.prefix.is_empty() {
            return &self.bucket;
        }
        let name = self
            .prefix
            .strip_suffix('/')
            .unwrap_or(&self.prefix)
            .rsplit('/')
            .next()
            .unwrap_or_default();
        if name.is_empty() { &self.prefix } else { name }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Column {
    Name,
    Size,
    Kind,
    Modified,
}

pub const WINDOW_ROWS: usize = 8192;
#[cfg(feature = "parquet")]
pub struct PendingDetection {
    pub id: u64,
    pub name: String,
    pub abort: tokio::task::AbortHandle,
}
#[cfg(feature = "parquet")]
impl Drop for PendingDetection {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

type Detections = std::collections::HashMap<String, Result<rummio_core::Detection, String>>;

pub struct Tab {
    pub detections: Detections,
    #[cfg(feature = "parquet")]
    pub detecting: Option<PendingDetection>,
    pub loc: Location,
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
    pub listing: Listing,
    pub filter: String,
    pub sort: Option<(Column, bool)>,
    pub rows: Vec<Arc<Entry>>,
    pub request: Option<u64>,
    pub loader: Option<gpui_kit::Task<()>>,
    pub io: rummio_core::Meter,
    pub start: usize,
    pub resume: Option<tokio::sync::oneshot::Sender<()>>,
    pub last_visible: u64,
    pub selected: Option<Arc<Entry>>,
    pub scroll: UniformListScrollHandle,
}

impl Tab {
    fn new(loc: Location) -> Self {
        Self {
            detections: Default::default(),
            #[cfg(feature = "parquet")]
            detecting: None,
            listing: Listing::Pending,
            loc,
            back: vec![],
            forward: vec![],
            sort: None,
            rows: vec![],
            request: None,
            loader: None,
            io: Default::default(),
            start: 0,
            resume: None,
            last_visible: 0,
            selected: None,
            filter: String::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn selected_name(&self) -> &str {
        self.selected
            .as_ref()
            .map_or("", |entry| entry.name.as_str())
    }

    pub fn detected(&self) -> Option<&rummio_core::Detection> {
        #[cfg(feature = "parquet")]
        if self.detecting.is_some() {
            return None;
        }
        self.detections.get(self.selected_name())?.as_ref().ok()
    }

    fn clear_detections(&mut self) {
        self.detections.clear();
        #[cfg(feature = "parquet")]
        {
            self.detecting = None;
        }
    }

    pub fn kind(&self, entry: &Entry) -> &'static str {
        entry_kind(entry, &self.detections)
    }

    pub fn filter(&mut self, filter: String) {
        let needle = filter.to_lowercase();
        self.filter = filter;
        if let Listing::Objects(entries) = &self.listing {
            self.rows = entries
                .iter()
                .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
                .cloned()
                .collect();
        } else {
            self.rows.clear();
        }
        if let Some((column, descending)) = self.sort {
            self.rows.sort_by(|a, b| {
                let order = match column {
                    Column::Name => a.name.cmp(&b.name),
                    Column::Size => a.length.cmp(&b.length),
                    Column::Kind => {
                        entry_kind(a, &self.detections).cmp(entry_kind(b, &self.detections))
                    }
                    Column::Modified => a.modified.cmp(&b.modified),
                };
                b.folder()
                    .cmp(&a.folder())
                    .then(if descending { order.reverse() } else { order })
            });
        }
        self.selected = self.selected.take().filter(|e| self.rows.contains(e));
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn sort_by(&mut self, col: Column) {
        self.sort = Some((col, self.sort == Some((col, false))));
        self.filter(self.filter.clone());
    }

    pub fn step(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let index = self
            .selected
            .as_ref()
            .and_then(|e| self.rows.iter().position(|r| r == e))
            .map(|i| i.saturating_add_signed(delta).min(self.rows.len() - 1))
            .unwrap_or(0);
        self.selected = Some(self.rows[index].clone());
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    pub fn append(&mut self, rows: Vec<rummio_core::Object>) {
        if self.listing == Listing::Pending {
            self.listing = Listing::Objects(vec![]);
        }
        let Listing::Objects(entries) = &mut self.listing else {
            return;
        };
        let start = entries.len();
        entries.extend(rows.into_iter().map(|row| Arc::new(Entry::from(row))));
        if self.filter.is_empty() && self.sort.is_none() {
            self.rows.extend_from_slice(&entries[start..]);
        } else {
            self.filter(self.filter.clone());
        }
    }

    pub fn advance(&mut self) {
        let Some(signal) = self.resume.take() else {
            return;
        };
        self.clear_page();
        let _ = signal.send(());
    }
    pub fn clear_page(&mut self) {
        self.clear_detections();
        if let Listing::Objects(entries) = &self.listing {
            self.start += entries.len();
        }
        self.selected = None;
        self.rows.clear();
        self.listing = Listing::Pending;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn fail(&mut self, error: String) {
        self.clear_detections();
        self.resume = None;
        self.selected = None;
        self.request = None;
        self.listing = Listing::Failed(error);
        self.rows.clear();
    }

    pub fn refresh(&mut self) {
        self.clear_detections();
        self.loader = None;
        self.resume = None;
        self.io = Default::default();
        self.start = 0;
        self.request = None;
        self.listing = Listing::Pending;
        self.filter(self.filter.clone());
    }

    fn replace(&mut self, loc: Location) -> Location {
        let old = std::mem::replace(&mut self.loc, loc);
        self.selected = None;
        self.filter.clear();
        self.sort = None;
        self.refresh();
        old
    }

    pub fn navigate(&mut self, loc: Location) {
        if self.loc != loc {
            let old = self.replace(loc);
            self.back.push(old);
            self.forward.clear();
        }
    }

    pub fn history(&mut self, forward: bool) {
        let next = if forward {
            self.forward.pop()
        } else {
            self.back.pop()
        };
        if let Some(next) = next {
            let old = self.replace(next);
            if forward {
                self.back.push(old)
            } else {
                self.forward.push(old)
            }
        }
    }
}

fn entry_kind(entry: &Entry, detections: &Detections) -> &'static str {
    detections
        .get(entry.name.as_str())
        .and_then(|r| r.as_ref().ok())
        .and_then(rummio_core::Detection::format)
        .map_or(entry.kind, rummio_core::Format::label)
}

#[derive(Default)]
pub struct Browser {
    pub accounts: Vec<CloudAccount>,
    pub tabs: Vec<Tab>,
    pub favorites: Vec<Location>,
    pub active: usize,
    pub pair: Option<[usize; 2]>,
}

impl Browser {
    pub fn open_first_bucket(&mut self) {
        if !self.tabs.is_empty() {
            return;
        }
        let location = self.accounts.iter().enumerate().find_map(|(i, account)| {
            account.regions.iter().find_map(|config| {
                account
                    .visible_buckets(config)
                    .next()
                    .map(|bucket| Location::new(AccountId(i), &bucket.name, ""))
            })
        });
        if let Some(location) = location {
            self.add(location);
        }
    }

    pub fn account(&self, id: AccountId) -> &CloudAccount {
        &self.accounts[id.0]
    }

    pub fn uri(&self, loc: &Location) -> String {
        loc.uri(self.account(loc.account).provider)
    }

    pub fn draft(&self) -> Self {
        Self {
            accounts: self.accounts.clone(),
            ..Self::default()
        }
    }

    fn account_name<'a>(
        &self,
        existing: Option<AccountId>,
        name: &'a str,
    ) -> Result<&'a str, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err(crate::strings::MISSING_NAME);
        }
        if self
            .accounts
            .iter()
            .enumerate()
            .any(|(i, a)| Some(AccountId(i)) != existing && a.name == name)
        {
            return Err(crate::strings::DUPLICATE_NAME);
        }
        Ok(name)
    }

    pub fn save_compatible_account(
        &mut self,
        existing: Option<AccountId>,
        name: &str,
        endpoint: &str,
        signing_region: &str,
        discover: bool,
    ) -> Result<AccountId, &'static str> {
        let name = self.account_name(existing, name)?;
        let code = signing_region.trim();
        if !rummio_core::valid_region_code(code, true) {
            return Err(crate::strings::INVALID_SIGNING_REGION);
        }
        let endpoint = rummio_core::https_endpoint(endpoint)
            .map_err(|_| crate::strings::INVALID_HTTPS_ENDPOINT)?;
        let region = Region::Code(code.to_owned().into());
        let config = RegionConfig {
            region: region.clone(),
            enabled: true,
            endpoint,
            discover,
        };
        if let Some(id) = existing {
            let account = &mut self.accounts[id.0];
            let old = account
                .compatible_region()
                .ok_or(crate::strings::PROVIDER_LOCKED)?;
            if old.endpoint != config.endpoint || old.region != region {
                account.buckets.retain(|b| b.manual);
                for bucket in &mut account.buckets {
                    bucket.region = region.clone();
                }
            }
            account.name = name.into();
            account.regions = vec![config];
            return Ok(id);
        }
        let id = AccountId(self.accounts.len());
        let mut account = CloudAccount::new(name, Provider::S3, &[]);
        account.s3_compatible = true;
        account.regions.push(config);
        self.accounts.push(account);
        Ok(id)
    }

    pub fn save_account(
        &mut self,
        existing: Option<AccountId>,
        provider: Provider,
        name: &str,
        regions: &[Region],
    ) -> Result<AccountId, &'static str> {
        let name = self.account_name(existing, name)?;
        if regions.is_empty()
            || regions
                .iter()
                .any(|r| !rummio_core::valid_region_code(r.code(), false))
        {
            return Err(crate::strings::MISSING_REGION);
        }
        if let Some(id) = existing {
            let account = &mut self.accounts[id.0];
            if account.provider != provider || account.compatible_region().is_some() {
                return Err(crate::strings::PROVIDER_LOCKED);
            }
            account.name = name.into();
            for config in &mut account.regions {
                config.enabled = regions.contains(&config.region);
            }
            for region in regions {
                if account.config(region.clone()).is_none() {
                    account
                        .regions
                        .push(RegionConfig::new(provider, region.clone()));
                }
            }
            return Ok(id);
        }
        let id = AccountId(self.accounts.len());
        self.accounts
            .push(CloudAccount::new(name, provider, regions));
        Ok(id)
    }

    pub fn save_endpoint(
        &mut self,
        id: AccountId,
        region: &Region,
        endpoint: &str,
        discover: Option<bool>,
    ) -> Result<(), &'static str> {
        let account = &mut self.accounts[id.0];
        if account.s3_compatible {
            return Err(crate::strings::PROVIDER_LOCKED);
        }
        let config = account
            .regions
            .iter_mut()
            .find(|c| &c.region == region)
            .ok_or(crate::strings::UNKNOWN_REGION)?;
        let endpoint = endpoint.trim();
        let normalized = rummio_core::https_endpoint(endpoint)
            .map_err(|_| crate::strings::INVALID_HTTPS_ENDPOINT)?;
        if config.endpoint != endpoint
            && rummio_core::https_endpoint(&config.endpoint).as_ref() != Ok(&normalized)
        {
            account
                .buckets
                .retain(|bucket| bucket.manual || &bucket.region != region);
        }
        // Persist the address the user confirmed, even if a later catalog changes its default.
        config.endpoint = endpoint.to_owned();
        if let Some(discover) = discover {
            config.discover = discover;
        }
        Ok(())
    }

    pub fn add_bucket(
        &mut self,
        id: AccountId,
        region: Region,
        name: &str,
    ) -> Result<Location, &'static str> {
        let name = name.trim();
        if !Location::valid_bucket(name) {
            return Err(crate::strings::INVALID_BUCKET);
        }
        self.accounts[id.0].remember_bucket(name, region)?;
        Ok(Location::new(id, name, ""))
    }

    pub fn go(&mut self, uri: &str) -> Result<(), &'static str> {
        let id = self
            .current()
            .ok_or(crate::strings::BUCKET_NOT_ADDED)?
            .loc
            .account;
        let account = self.account(id);
        let mut loc =
            Location::parse(id, account.provider, uri).ok_or(crate::strings::INVALID_URI)?;
        if account.bucket_region(&loc.bucket).is_none() {
            return Err(crate::strings::BUCKET_NOT_ADDED);
        }
        if !loc.prefix.is_empty() && !loc.prefix.ends_with('/') {
            loc.prefix.push('/');
        }
        rummio_core::check_key(&loc.prefix).map_err(|_| crate::strings::AMBIGUOUS_PATH)?;
        self.tabs[self.active].navigate(loc);
        Ok(())
    }

    pub fn region(&self, loc: &Location) -> Option<Region> {
        self.account(loc.account).bucket_region(&loc.bucket)
    }

    pub fn current(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub fn current_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    pub fn focus(&mut self, index: usize) {
        if let Some(pair) = &mut self.pair
            && !pair.contains(&index)
        {
            let side = usize::from(pair[1] == self.active);
            pair[side] = index;
        }
        self.active = index;
    }

    pub fn add(&mut self, loc: Location) {
        self.tabs.push(Tab::new(loc));
        self.focus(self.tabs.len() - 1);
    }

    pub fn open(&mut self, loc: Location) {
        if let Some(i) = self.tabs.iter().position(|t| t.loc == loc) {
            self.focus(i);
        } else {
            self.add(loc);
        }
    }

    pub fn close(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if let Some([left, right]) = self.pair {
            if index == left || index == right {
                self.active = if index == left { right } else { left };
                self.pair = None;
            } else {
                self.pair = Some([left, right].map(|i| i - usize::from(i > index)));
            }
        }
        self.tabs.remove(index);
        if self.active > index || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    pub fn split(&mut self) {
        if self.pair.take().is_some() {
            return;
        }
        let Some(tab) = self.current() else { return };
        let account = tab.loc.account;
        let other = self
            .tabs
            .iter()
            .position(|t| t.loc.account != account && !matches!(t.listing, Listing::Failed(_)))
            .or_else(|| (0..self.tabs.len()).find(|i| *i != self.active))
            .unwrap_or_else(|| {
                let loc = self.tabs[self.active].loc.clone();
                self.tabs.push(Tab::new(loc));
                self.tabs.len() - 1
            });
        self.pair = Some([self.active, other]);
    }

    pub fn favorite(&mut self, loc: Location) {
        if let Some(i) = self.favorites.iter().position(|l| *l == loc) {
            self.favorites.remove(i);
        } else {
            self.favorites.push(loc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::regions::{BEIJING, OREGON, SHANGHAI};

    fn object(name: &str, size: Option<u64>) -> rummio_core::Object {
        rummio_core::Object {
            name: name.into(),
            size,
            modified: None,
            etag: None,
        }
    }

    fn workspace() -> Browser {
        let mut b = Browser::default();
        let first = b
            .save_account(None, Provider::Tos, "First", &[BEIJING, SHANGHAI])
            .unwrap();
        let second = b
            .save_account(None, Provider::Tos, "Second", &[BEIJING])
            .unwrap();
        let third = b
            .save_account(None, Provider::S3, "Third", &[OREGON])
            .unwrap();
        for (id, region) in [(first, BEIJING), (second, BEIJING), (third, OREGON)] {
            b.accounts[id.0].buckets.push(Bucket {
                name: "shared".into(),
                region,
                manual: false,
            });
            b.add(Location::new(id, "shared", "data/"));
            let tab = b.current_mut().unwrap();
            if id == second {
                tab.fail("Access denied".into());
            } else {
                tab.append(vec![object("row", Some(id.0 as u64 + 1))]);
                tab.step(1);
            }
        }
        b.focus(0);
        b.favorite(b.tabs[0].loc.clone());
        b
    }

    #[test]
    fn startup_waits_for_a_visible_bucket_and_preserves_user_navigation() {
        let mut b = Browser::default();
        b.open_first_bucket();
        b.split();
        assert!(b.accounts.is_empty() && b.favorites.is_empty() && b.current().is_none());
        assert!(b.pair.is_none());
        assert!(b.go("some-bucket").is_err());

        let first = b
            .save_account(None, Provider::Tos, "First", &[BEIJING, SHANGHAI])
            .unwrap();
        b.accounts[first.0].buckets.push(Bucket {
            name: "hidden".into(),
            region: BEIJING,
            manual: false,
        });
        b.save_endpoint(first, &BEIJING, "tos-cn-beijing.volces.com", Some(false))
            .unwrap();
        b.add_bucket(first, SHANGHAI, "disabled").unwrap();
        b.save_account(Some(first), Provider::Tos, "First", &[BEIJING])
            .unwrap();
        b.open_first_bucket();
        assert!(b.current().is_none());

        let second = b
            .save_account(None, Provider::S3, "Second", &[OREGON])
            .unwrap();
        let loc = b.add_bucket(second, OREGON, "visible").unwrap();
        b.open_first_bucket();
        assert_eq!(b.current().unwrap().loc, loc);
        b.go("visible/data").unwrap();
        b.add_bucket(first, BEIJING, "another").unwrap();
        b.open_first_bucket();
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(
            b.current().unwrap().loc,
            Location::new(second, "visible", "data/")
        );
        b.close(0);
        assert!(b.current().is_none());
        b.open_first_bucket();
        assert_eq!(b.current().unwrap().loc.account, first);
    }

    #[test]
    fn region_settings_are_isolated_and_preserve_open_locations() {
        let mut b = workspace();
        let id = AccountId(0);
        b.save_endpoint(id, &SHANGHAI, "shanghai.example.com", None)
            .unwrap();
        let selected = b.current().unwrap().selected.clone();
        let favorites = b.favorites.clone();
        assert_eq!(b.region(&b.current().unwrap().loc), Some(BEIJING));
        assert!(b.add_bucket(id, SHANGHAI, "shared").is_err());
        assert!(b.save_endpoint(id, &BEIJING, "", Some(false)).is_err());
        assert!(b.account(id).config(BEIJING).unwrap().discover);
        b.save_endpoint(id, &BEIJING, "storage.example.com", Some(false))
            .unwrap();
        let dev = b.account(id);
        assert_eq!(dev.visible_buckets(dev.config(BEIJING).unwrap()).count(), 0);
        assert_eq!(
            dev.config(SHANGHAI).unwrap().endpoint,
            "shanghai.example.com"
        );
        assert_eq!(
            b.account(AccountId(1)).config(BEIJING).unwrap().endpoint,
            "tos-cn-beijing.volces.com"
        );
        b.save_account(Some(id), Provider::Tos, "Dev", &[SHANGHAI])
            .unwrap();
        assert!(!b.account(id).config(BEIJING).unwrap().enabled);
        b.save_account(Some(id), Provider::Tos, "Dev", &[BEIJING, SHANGHAI])
            .unwrap();
        assert_eq!(
            b.account(id).config(BEIJING).unwrap().endpoint,
            "storage.example.com"
        );
        assert_eq!(b.current().unwrap().selected, selected);
        assert_eq!(b.favorites, favorites);
        b.add_bucket(id, BEIJING, "shared").unwrap();
        let dev = b.account(id);
        assert_eq!(dev.visible_buckets(dev.config(BEIJING).unwrap()).count(), 1);
    }

    #[test]
    fn endpoint_changes_invalidate_only_discovered_buckets_for_that_region() {
        let mut b = workspace();
        let id = AccountId(0);
        b.add_bucket(id, BEIJING, "manual").unwrap();
        b.accounts[id.0].buckets.push(Bucket {
            name: "other".into(),
            region: SHANGHAI,
            manual: false,
        });
        b.save_endpoint(id, &BEIJING, "https://tos-cn-beijing.volces.com/", None)
            .unwrap();
        assert_eq!(b.account(id).bucket_region("shared"), Some(BEIJING));
        b.save_endpoint(id, &BEIJING, "proxy.example.com", None)
            .unwrap();
        assert_eq!(b.account(id).bucket_region("shared"), None);
        assert_eq!(b.account(id).bucket_region("manual"), Some(BEIJING));
        assert_eq!(b.account(id).bucket_region("other"), Some(SHANGHAI));
    }

    #[test]
    fn page_handoff_releases_rows_and_cancels_waiters_on_refresh() {
        let mut tab = Tab::new(Location::new(AccountId(7), "example", ""));
        let rows = (0..WINDOW_ROWS)
            .map(|i| rummio_core::Object {
                name: i.to_string(),
                size: Some(7),
                modified: None,
                etag: None,
            })
            .collect();
        tab.append(rows);
        tab.step(1);
        let first = Arc::downgrade(&tab.rows[0]);
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        tab.resume = Some(tx);
        tab.advance();
        rx.try_recv().unwrap();
        assert_eq!(tab.start, WINDOW_ROWS);
        assert!(first.upgrade().is_none());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        tab.resume = Some(tx);
        tab.refresh();
        assert_eq!(tab.start, 0);
        assert_eq!(
            rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
    }

    #[test]
    fn only_confirmed_formats_affect_types_and_actions_on_this_page() {
        use rummio_core::{Detection, Format};
        let mut tab = Tab::new(Location::new(AccountId(7), "example", ""));
        tab.append(
            [
                "logs.lance",
                "records.lance/",
                "text.parquet",
                "v1.metadata.json",
                "no-extension",
            ]
            .into_iter()
            .map(|name| rummio_core::Object {
                name: name.into(),
                size: (!name.ends_with('/')).then_some(100),
                modified: None,
                etag: None,
            })
            .collect(),
        );
        for row in &tab.rows {
            tab.selected = Some(row.clone());
            assert_eq!(
                tab.kind(row),
                if row.folder() {
                    crate::strings::FOLDER
                } else {
                    crate::strings::FILE
                }
            );
            assert!(tab.detected().is_none());
        }
        tab.selected = Some(tab.rows[0].clone());
        tab.detections.insert(
            "logs.lance".into(),
            Ok(Detection::Identified(Format::Parquet)),
        );
        tab.detections
            .insert("records.lance/".into(), Ok(Detection::Unknown));
        tab.detections
            .insert("text.parquet".into(), Err("Access denied".into()));
        tab.detections.insert(
            "no-extension".into(),
            Ok(Detection::Identified(Format::LanceFile)),
        );
        tab.sort_by(Column::Kind);
        assert_eq!(tab.kind(&tab.rows[0]), crate::strings::FOLDER);
        assert_eq!(tab.kind(&tab.rows[1]), crate::strings::FILE);
        assert_eq!(tab.kind(&tab.rows[2]), crate::strings::FILE);
        assert_eq!(tab.kind(&tab.rows[3]), "Lance");
        assert_eq!(tab.kind(&tab.rows[4]), "Parquet");
        assert_eq!(
            tab.detected().and_then(Detection::format),
            Some(Format::Parquet)
        );
        tab.refresh();
        assert!(tab.detections.is_empty());
    }

    #[test]
    fn changing_location_invalidates_the_pending_request_and_selection() {
        let mut tab = Tab::new(Location::new(AccountId(7), "example", ""));
        assert_eq!(tab.listing, Listing::Pending);
        tab.request = Some(8);
        tab.append(vec![rummio_core::Object {
            name: "folder/".into(),
            size: None,
            modified: None,
            etag: None,
        }]);
        tab.step(1);
        tab.navigate(Location::new(AccountId(7), "example", "folder/"));
        assert!(tab.request.is_none());
        assert!(tab.selected.is_none() && tab.rows.is_empty());
        assert_eq!(tab.listing, Listing::Pending);
        tab.request = Some(9);
        tab.fail("Cancelled".into());
        assert_eq!(tab.request, None);
        assert!(matches!(tab.listing, Listing::Failed(_)));
        tab.refresh();
        assert_eq!(tab.listing, Listing::Pending);
    }

    #[test]
    fn new_accounts_get_their_own_bucket_list() {
        let mut b = Browser::default();
        let id = b
            .save_account(None, Provider::S3, " QA ", &[OREGON])
            .unwrap();
        assert_eq!(b.account(id).name, "QA");
        assert!(b.account(id).config(OREGON).is_some());
        assert!(b.account(id).buckets.is_empty());
        assert!(
            b.save_account(None, Provider::Tos, "QA", &[BEIJING])
                .is_err()
        );
        assert!(
            b.save_account(None, Provider::Tos, "  ", &[BEIJING])
                .is_err()
        );
        let loc = b.add_bucket(id, OREGON, "shared").unwrap();
        b.open(loc);
        assert_eq!(b.uri(&b.current().unwrap().loc), "s3://shared/");
        assert!(b.go("tos://shared/").is_err());
        assert_eq!(b.current().unwrap().loc.account, id);
        assert_eq!(id, AccountId(0));
        assert_eq!(b.accounts.len(), 1);
        assert_eq!(b.current().unwrap().listing, Listing::Pending);
    }

    #[test]
    fn manual_bucket_does_not_require_listing_or_change_other_accounts() {
        let mut b = workspace();
        let id = AccountId(1);
        b.save_endpoint(id, &BEIJING, "tos-cn-beijing.volces.com", Some(false))
            .unwrap();
        let count = b.account(id).buckets.len();
        for invalid in ["", "tos://raw", "raw/path", "bad name"] {
            assert!(b.add_bucket(id, BEIJING, invalid).is_err());
        }
        assert_eq!(b.active, 0);
        let loc = b.add_bucket(id, BEIJING, " raw-data ").unwrap();
        b.open(loc);
        let tabs = b.tabs.len();
        let loc = b.add_bucket(id, BEIJING, "raw-data").unwrap();
        b.open(loc);
        assert_eq!(b.tabs.len(), tabs);
        assert_eq!(b.current().unwrap().loc, Location::new(id, "raw-data", ""));
        assert_eq!(b.current().unwrap().listing, Listing::Pending);
        assert_eq!(b.account(id).buckets.len(), count + 1);
        assert!(
            !b.account(AccountId(0))
                .buckets
                .iter()
                .any(|s| s.name == "raw-data")
        );
        let a = b.account(id);
        assert_eq!(
            a.visible_buckets(a.config(BEIJING).unwrap())
                .next()
                .unwrap()
                .name,
            "raw-data"
        );
    }

    #[test]
    fn location_keeps_the_original_prefix_and_identity() {
        for prefix in ["", "a//b/", "a///", "/a b/中文", "file%2F"] {
            let loc = Location::new(AccountId(0), "shared", prefix);
            assert_eq!(
                Location::parse(AccountId(0), Provider::Tos, &loc.uri(Provider::Tos)),
                Some(loc.clone())
            );
            assert!(Location::parse(AccountId(2), Provider::S3, &loc.uri(Provider::Tos)).is_none());
        }
        assert!(Location::parse(AccountId(0), Provider::Tos, "tos:///missing-bucket").is_none());
        let mut b = workspace();
        assert!(b.go("tos://shared/a//b/").is_err());
        let second = b.tabs[1].loc.clone();
        assert_eq!(second.uri(Provider::Tos), b.tabs[0].loc.uri(Provider::Tos));
        b.favorite(second.clone());
        assert!(b.favorites.contains(&second));
        assert!(b.favorites.contains(&b.tabs[0].loc));
        b.open(second);
        assert_eq!(b.active, 1);
        assert_eq!(
            b.current().unwrap().listing,
            Listing::Failed("Access denied".into())
        );
        b.open(b.tabs[0].loc.clone());
        assert_eq!(
            b.current().unwrap().selected.as_ref().unwrap().length,
            Some(1)
        );
        assert_eq!(b.tabs[1].listing, Listing::Failed("Access denied".into()));
    }

    #[test]
    fn split_preserves_selection_and_history_on_each_side() {
        let mut b = workspace();
        b.split();
        assert_eq!(b.pair, Some([0, 2]));
        b.focus(2);
        assert_eq!(
            b.current().unwrap().selected.as_ref().unwrap().length,
            Some(3)
        );
        let original = b.current().unwrap().loc.clone();
        b.current_mut()
            .unwrap()
            .navigate(Location::new(AccountId(2), "shared", ""));
        assert!(b.current().unwrap().selected.is_none());
        b.focus(0);
        assert!(b.current().unwrap().back.is_empty());
        assert_eq!(
            b.current().unwrap().selected.as_ref().unwrap().length,
            Some(1)
        );
        b.focus(2);
        b.current_mut().unwrap().history(false);
        assert_eq!(b.current().unwrap().loc, original);
        b.current_mut().unwrap().history(true);
        assert!(b.current().unwrap().loc.prefix.is_empty());
        b.split();
        assert!(b.pair.is_none());
        assert_eq!(b.active, 2);
    }

    #[test]
    fn closing_tabs_keeps_the_visible_panes_valid() {
        let mut b = workspace();
        b.split();
        b.close(1);
        assert_eq!(b.pair, Some([0, 1]));
        b.close(0);
        assert_eq!(b.current().unwrap().loc.account, AccountId(2));
        assert_eq!(b.pair, None);
        b.split();
        assert_eq!(b.pair, Some([0, 1]));
        b.add(Location::new(AccountId(0), "shared", "scratch/"));
        assert_eq!(b.pair, Some([2, 1]));
        assert_eq!(b.current().unwrap().listing, Listing::Pending);
        b.close(2);
        assert_eq!(b.active, 1);
        assert!(b.pair.is_none());
    }

    #[test]
    fn sorting_keeps_directories_first_and_selection_on_the_same_key() {
        let mut tab = Tab::new(Location::new(AccountId(0), "data", ""));
        tab.append(vec![
            object("large", Some(99)),
            object("folder/", None),
            object("small.json", Some(2)),
        ]);
        tab.step(1);
        let selected = tab.selected.clone();
        tab.sort_by(Column::Size);
        assert_eq!(tab.rows.last().cloned(), selected);
        tab.sort_by(Column::Size);
        assert!(tab.rows[0].folder());
        assert_eq!(tab.rows.iter().find(|e| !e.folder()).cloned(), selected);
        assert_eq!(tab.selected, selected);
        tab.filter("JSON".into());
        assert!(tab.selected.is_none());
        assert_eq!(tab.rows.len(), 1);
        tab.step(1);
        assert_eq!(tab.selected, Some(tab.rows[0].clone()));
        tab.filter("missing".into());
        tab.step(-1);
        assert!(tab.selected.is_none());
        assert!(matches!(tab.listing, Listing::Objects(ref rows) if rows.len()==3));
    }
}
