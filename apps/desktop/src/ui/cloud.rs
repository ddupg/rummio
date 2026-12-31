use super::*;
use crate::{
    browser::CloudAccount,
    regions::{Bucket, RegionConfig},
    strings,
};
use rummio_core::{Account, Client, Favorite, Source, State};

impl CloudAccount {
    fn record(&self) -> Account {
        Account {
            id: self.id.clone(),
            revision: self.revision,
            name: self.name.clone(),
            provider: self.provider,
            s3_compatible: self.s3_compatible,
            regions: self
                .regions
                .iter()
                .map(|r| rummio_core::Region {
                    code: r.region.code().into(),
                    enabled: r.enabled,
                    network: r.network,
                    custom_endpoint: r.custom_endpoint.clone(),
                    discover: r.discover,
                })
                .collect(),
            buckets: self
                .buckets
                .iter()
                .map(|b| rummio_core::Bucket {
                    name: b.name.clone(),
                    region: b.region.code().into(),
                    manual: b.manual,
                })
                .collect(),
        }
    }

    fn from_record(a: Account) -> Result<Self, String> {
        let lookup = |code: &str| {
            if !rummio_core::valid_region_code(code, a.s3_compatible) {
                return Err(format!("{} {code}", strings::UNKNOWN_REGION));
            }
            Ok(if a.s3_compatible {
                Region::Code(code.to_owned().into())
            } else {
                a.provider.resolve(code)
            })
        };
        let regions = a
            .regions
            .into_iter()
            .map(|r| {
                Ok(RegionConfig {
                    region: lookup(&r.code)?,
                    enabled: r.enabled,
                    network: r.network,
                    custom_endpoint: r.custom_endpoint,
                    discover: r.discover,
                })
            })
            .collect::<Result<_, String>>()?;
        let buckets = a
            .buckets
            .into_iter()
            .map(|b| {
                Ok(Bucket {
                    name: b.name,
                    region: lookup(&b.region)?,
                    manual: b.manual,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            id: a.id,
            revision: a.revision,
            provider: a.provider,
            s3_compatible: a.s3_compatible,
            name: a.name,
            regions,
            buckets,
        })
    }
}

fn restore_browser(
    accounts: Vec<Account>,
    favorites: Vec<Favorite>,
) -> Result<(Browser, Option<String>), String> {
    let mut browser = Browser::default();
    let mut notice = None;
    for account in accounts {
        match CloudAccount::from_record(account) {
            Ok(account) => browser.accounts.push(account),
            Err(error) => notice = Some(error),
        }
    }
    if browser.accounts.is_empty()
        && let Some(error) = notice
    {
        return Err(error);
    }
    for fav in favorites {
        if let Some(i) = browser.accounts.iter().position(|a| a.id == fav.account) {
            browser
                .favorites
                .push(Location::new(AccountId(i), &fav.bucket, &fav.prefix));
        } else {
            notice.get_or_insert_with(|| strings::MISSING_FAVORITE.into());
        }
    }
    browser.open_first_bucket();
    Ok((browser, notice))
}

impl Workspace {
    pub(super) fn initialize(cx: &mut Context<Self>) {
        let init = tokio::task::spawn_blocking(State::local);
        cx.spawn(async move |this, cx| {
            let result = async {
                let state = init.await.map_err(|_| rummio_core::Error::Stopped)??;
                let client = Client::new(state);
                let accounts = client.accounts().await?;
                let favorites = client.favorites().await?;
                let catalog = client.catalog().await?;
                Ok::<_, rummio_core::Error>((client, accounts, favorites, catalog))
            }
            .await
            .map_err(|error| error.to_string())
            .and_then(|(client, accounts, favorites, catalog)| {
                let (browser, notice) = restore_browser(accounts, favorites)?;
                Ok((client, browser, notice, catalog))
            });
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((client, browser, notice, catalog)) => {
                        this.cloud = Some(client);
                        this.browser = browser;
                        this.notice = notice;
                        this.catalog = catalog;
                    }
                    Err(error) => this.load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn load_access_key_id(
        &self,
        id: AccountId,
        field: EntityId,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.cloud.clone() else {
            return;
        };
        let account = self.browser.account(id);
        let account_id = account.id.clone();
        let revision = account.revision;
        cx.spawn(async move |this, cx| {
            let result = client.access_key_id(account_id, revision).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(editor) = &mut this.editor
                    && editor.field.entity_id() == field
                {
                    editor.saved_key = Some(result.map_err(|e| e.to_string()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn save_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let editor = self.editor.as_ref().unwrap();
        let value = editor.field.read(cx).value();
        let mut draft = self.browser.draft();
        let mut open = None;
        let id = match editor.mode.clone() {
            Edit::Account(existing, _) => {
                match editor.connection.as_ref().expect("account connection") {
                    settings::Connection::Compatible(fields) => draft.save_compatible_account(
                        existing,
                        &value,
                        &fields.endpoint.read(cx).value(),
                        &fields.region.read(cx).value(),
                        editor.discover,
                    )?,
                    settings::Connection::Regions(picker) => {
                        picker.save(&mut draft, existing, &value, cx)?
                    }
                }
            }
            Edit::Network(id, region) => {
                draft.save_endpoint(id, &region, &value, Some(editor.discover))?;
                id
            }
            Edit::Bucket(id, region) => {
                let mut loc = draft.add_bucket(id, region, &value)?;
                if let Some(field) = &editor.prefix {
                    loc.prefix = field.read(cx).value().to_string();
                    if !loc.prefix.is_empty() && !loc.prefix.ends_with('/') {
                        loc.prefix.push('/');
                    }
                }
                rummio_core::check_key(&loc.prefix).map_err(|e| e.to_string())?;
                open = Some(loc);
                id
            }
            _ => unreachable!(),
        };
        let current = draft.accounts.remove(id.0);
        let client = self.cloud.clone().ok_or(strings::STATE_UNAVAILABLE)?;
        let credentials = editor
            .credentials
            .as_ref()
            .map(|fields| fields.read(cx))
            .transpose()?;
        self.saving = true;
        let record = current.record();
        cx.spawn_in(window, async move |this, cx| {
            let result = client
                .save(record, credentials)
                .await
                .map_err(|e| e.to_string())
                .and_then(CloudAccount::from_record);
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.saving = false;
                    match result {
                        Ok(account) => this.saved(id, account, open, window, cx),
                        Err(error) => {
                            if let Some(editor) = &mut this.editor {
                                editor.error = Some(error);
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

    fn saved(
        &mut self,
        id: AccountId,
        current: CloudAccount,
        open: Option<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar = true;
        self.collapsed.remove(&id);
        if id.0 == self.browser.accounts.len() {
            self.browser.accounts.push(current);
            self.tree_scroll.set_offset(point(px(0.), px(0.)));
        } else {
            self.browser.accounts[id.0] = current;
            for tab in &mut self.browser.tabs {
                if tab.loc.account == id {
                    tab.refresh();
                }
            }
        }
        self.discovery.remove(&id);
        if let Some(loc) = open {
            if let Some(region) = self.browser.region(&loc) {
                self.folded_regions.remove(&(id, region));
            }
            self.browser.open(loc);
        } else {
            self.browser.open_first_bucket();
            self.discover(id, cx);
        }
        self.editor = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn load_visible(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.cloud.clone() else {
            return;
        };
        let active = self.browser.active;
        let pair = self.browser.pair;
        // Retain two active panes plus at most two recently visited cloud windows.
        self.next_request += 1;
        let mut inactive = Vec::new();
        for (i, tab) in self.browser.tabs.iter_mut().enumerate() {
            if i == active || pair.is_some_and(|p| p.contains(&i)) {
                tab.last_visible = self.next_request;
            } else if tab.request.is_some() || matches!(tab.listing, Listing::Objects(_)) {
                inactive.push((tab.last_visible, i));
            }
        }
        inactive.sort_unstable_by(|a, b| b.cmp(a));
        for (_, i) in inactive.into_iter().skip(2) {
            self.browser.tabs[i].refresh();
        }
        for (i, tab) in self.browser.tabs.iter_mut().enumerate() {
            if !(i == active || pair.is_some_and(|p| p.contains(&i)))
                || tab.listing != Listing::Pending
                || tab.request.is_some()
            {
                continue;
            }
            let account = &self.browser.accounts[tab.loc.account.0];
            let source = Source {
                account: account.id.clone(),
                revision: account.revision,
                bucket: tab.loc.bucket.clone(),
            };
            tab.io = Default::default();
            let mut pages = client.browse(source, tab.loc.prefix.clone(), tab.io.clone());
            self.next_request += 1;
            let request = self.next_request;
            tab.request = Some(request);
            tab.loader = Some(cx.spawn(async move |this, cx| {
                loop {
                    let next = pages.next().await;
                    if let Some(Ok(batch)) = &next {
                        let pause = this
                            .update(cx, |this, cx| {
                                let tab = this
                                    .browser
                                    .tabs
                                    .iter_mut()
                                    .find(|tab| tab.request == Some(request))?;
                                if let Listing::Objects(entries) = &tab.listing
                                    && entries.len() + batch.len() > crate::browser::WINDOW_ROWS
                                {
                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                    tab.resume = Some(tx);
                                    cx.notify();
                                    Some(rx)
                                } else {
                                    None
                                }
                            })
                            .ok()
                            .flatten();
                        if let Some(rx) = pause
                            && rx.await.is_err()
                        {
                            break;
                        }
                    }
                    let stop = this
                        .update(cx, |this, cx| {
                            let Some(tab) = this
                                .browser
                                .tabs
                                .iter_mut()
                                .find(|tab| tab.request == Some(request))
                            else {
                                return true;
                            };
                            // Use saved buckets until this account has unlocked for browsing.
                            // A denied Keychain prompt must not trigger another one for discovery.
                            let account = tab.loc.account;
                            let unlocked = matches!(
                                next,
                                None | Some(Ok(_) | Err(rummio_core::Error::Storage(_)))
                            );
                            let done = match next {
                                Some(Ok(rows)) => {
                                    tab.append(rows);
                                    false
                                }
                                Some(Err(error)) => {
                                    tab.fail(error.to_string());
                                    true
                                }
                                None => {
                                    if tab.listing == Listing::Pending {
                                        tab.listing = Listing::Objects(vec![]);
                                    }
                                    true
                                }
                            };
                            if done {
                                tab.request = None;
                            }
                            if unlocked && !this.discovery.contains_key(&account) {
                                this.discover(account, cx);
                            }
                            cx.notify();
                            done
                        })
                        .unwrap_or(true);
                    if stop {
                        break;
                    }
                }
            }));
        }
    }
}
pub(super) enum Discovery {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub source: Source,
    pub key: String,
}
pub(super) struct Inspection {
    pub target: Target,
    pub result: Option<Result<rummio_core::Properties, String>>,
    request: u64,
}

impl Workspace {
    pub(super) fn discover(&mut self, id: AccountId, cx: &mut Context<Self>) {
        let account = self.browser.account(id);
        if !account.regions.iter().any(|r| r.enabled && r.discover)
            || matches!(self.discovery.get(&id), Some(Discovery::Loading))
        {
            return;
        }
        let Some(client) = self.cloud.clone() else {
            return;
        };
        self.discovery.insert(id, Discovery::Loading);
        let name = account.id.clone();
        let revision = account.revision;
        let work = tokio::spawn(async move { client.discover(name, revision).await });
        cx.spawn(async move |this, cx| {
            let result = work
                .await
                .unwrap_or(Err(rummio_core::Error::Stopped))
                .map_err(|e| e.to_string())
                .and_then(CloudAccount::from_record);
            let _ = this.update(cx, |this, cx| {
                if this.browser.account(id).revision != revision {
                    return;
                }
                match result {
                    Ok(a) => {
                        this.discovery.insert(id, Discovery::Ready);
                        let old = &this.browser.accounts[id.0];
                        for tab in &mut this.browser.tabs {
                            if tab.loc.account == id
                                && old.bucket_region(&tab.loc.bucket)
                                    != a.bucket_region(&tab.loc.bucket)
                            {
                                tab.refresh();
                            }
                        }
                        this.browser.accounts[id.0] = a;
                        this.browser.open_first_bucket();
                    }
                    Err(e) => {
                        this.discovery.insert(id, Discovery::Failed(e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_favorite(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.browser.current() else {
            return;
        };
        let loc = tab.loc.clone();
        let account = self.browser.account(loc.account).id.clone();
        let Some(client) = self.cloud.clone() else {
            return;
        };
        if !self.pending_favorites.insert(loc.clone()) {
            return;
        }
        let add = !self.browser.favorites.contains(&loc);
        let fav = rummio_core::Favorite {
            account,
            bucket: loc.bucket.clone(),
            prefix: loc.prefix.clone(),
        };
        cx.spawn(async move |this, cx| {
            let result = client.set_favorite(fav, add).await;
            let _ = this.update(cx, |this, cx| {
                this.pending_favorites.remove(&loc);
                match result {
                    Ok(()) => this.browser.favorite(loc),
                    Err(e) => this.notice = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn inspection_target(&self) -> Option<Target> {
        self.selected_target()
            .filter(|target| !target.key.ends_with('/'))
    }

    pub(super) fn selected_target(&self) -> Option<Target> {
        let tab = self.browser.current()?;
        let name = tab.selected_name();
        if name.is_empty() && tab.loc.prefix.is_empty() {
            return None;
        }
        let account = self.browser.account(tab.loc.account);
        Some(Target {
            source: Source {
                account: account.id.clone(),
                revision: account.revision,
                bucket: tab.loc.bucket.clone(),
            },
            key: format!("{}{}", tab.loc.prefix, name),
        })
    }

    pub(super) fn data_target(&self) -> Option<(Target, rummio_core::Format)> {
        let detected = self.browser.current()?.detected()?;
        let format = detected.format()?;
        let mut target = self.selected_target()?;
        if let rummio_core::Detection::IcebergMetadata(key) = detected {
            target.key = key.clone();
        }
        format.root(&target.key)?;
        Some((target, format))
    }

    #[cfg(feature = "parquet")]
    pub(super) fn detect(
        &mut self,
        then: Option<Command>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(target)) = (self.cloud.clone(), self.selected_target()) else {
            return;
        };
        self.next_request += 1;
        let id = self.next_request;
        let Some(tab) = self.browser.current_mut() else {
            return;
        };
        let name = tab.selected_name().to_owned();
        let meter = rummio_core::Meter::default();
        tab.io = meter.clone();
        let task =
            tokio::spawn(async move { client.detect(target.source, &target.key, meter).await });
        tab.detecting = Some(crate::browser::PendingDetection {
            id,
            name,
            abort: task.abort_handle(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task
                .await
                .unwrap_or(Err(rummio_core::Error::Stopped))
                .map_err(|e| e.to_string());
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let Some(tab) = this.browser.current_mut() else {
                        return;
                    };
                    if tab.detecting.as_ref().is_none_or(|d| d.id != id) {
                        return;
                    }
                    let pending = tab.detecting.take().unwrap();
                    if pending.name != tab.selected_name() {
                        return;
                    }
                    tab.detections.insert(pending.name.clone(), result);
                    if matches!(tab.sort, Some((Column::Kind, _))) {
                        tab.filter(tab.filter.clone());
                    }
                    if let Some(action) = then
                        && this.data_target().is_some()
                        && this.editor.is_none()
                        && this.preview.is_none()
                        && !this.saving
                        && !this.details
                    {
                        this.dispatch(action, window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn inspect(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(target)) = (self.cloud.clone(), self.inspection_target()) else {
            return;
        };
        if self.properties.as_ref().is_some_and(|p| p.result.is_none()) {
            return;
        }
        self.next_request += 1;
        let request = self.next_request;
        let key = target.key.clone();
        let source = target.source.clone();
        self.properties = Some(Inspection {
            target,
            request,
            result: None,
        });
        let meter = rummio_core::Meter::default();
        if let Some(tab) = self.browser.current_mut() {
            tab.io = meter.clone();
        }
        let work = tokio::spawn(async move { client.stat(source, &key, meter).await });
        cx.spawn(async move |this, cx| {
            let result = work
                .await
                .unwrap_or(Err(rummio_core::Error::Stopped))
                .map_err(|e| e.to_string());
            let _ = this.update(cx, |this, cx| {
                if let Some(inspection) = &mut this.properties
                    && inspection.request == request
                {
                    inspection.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Account, AccountId, Browser, Favorite, Location, Provider, restore_browser};
    use crate::regions::BEIJING;

    #[test]
    fn compatible_connection_restores_its_scope_and_rebinds_manual_buckets() {
        let mut browser = Browser::default();
        let save = |b: &mut Browser, id, host, code| {
            b.save_compatible_account(id, "Lab", host, code, true)
        };
        for (host, code) in [
            ("", "auto"),
            ("http://lab.example", "auto"),
            ("lab.example/bucket", "auto"),
            ("lab.example", " "),
            ("lab.example", "a/b"),
        ] {
            assert!(save(&mut browser, None, host, code).is_err());
        }
        assert!(browser.accounts.is_empty());
        let id = save(&mut browser, None, "lab.example:9443", " lab_1.eu ").unwrap();
        let region = browser
            .account(id)
            .compatible_region()
            .unwrap()
            .region
            .clone();
        browser.add_bucket(id, region.clone(), "manual").unwrap();
        let mut record = browser.account(id).record();
        record.buckets.push(rummio_core::Bucket {
            name: "discovered".into(),
            region: "lab_1.eu".into(),
            manual: false,
        });
        let (mut restored, notice) = restore_browser(vec![record.clone()], vec![]).unwrap();
        assert!(notice.is_none());
        assert_eq!(restored.account(id).record(), record);
        assert_eq!(
            restored.region(&restored.current().unwrap().loc),
            Some(region.clone())
        );
        assert!(
            restored
                .save_endpoint(id, &region, "example.com", Some(true))
                .is_err()
        );
        let target = record.target("manual").unwrap();
        assert_eq!(target.provider, Provider::S3);
        assert_eq!(target.region, "lab_1.eu");
        assert_eq!(target.endpoint, "https://lab.example:9443");

        save(&mut restored, Some(id), &target.endpoint, "us-east-1").unwrap();
        let changed = restored.account(id).record();
        assert!(changed.s3_compatible);
        assert!(changed.target("discovered").is_err());
        let manual = changed.target("manual").unwrap();
        assert_eq!(manual.region, "us-east-1");
        assert_eq!(manual.endpoint, target.endpoint);
        assert!(
            restored
                .save_account(Some(id), Provider::S3, "Lab", &[crate::regions::OREGON])
                .is_err()
        );
    }

    #[test]
    fn unlisted_regions_keep_independent_endpoints_across_restart() {
        use crate::regions::ProviderRegions;
        for (provider, expected) in [
            (Provider::S3, "s3.lab-9.amazonaws.com"),
            (Provider::Tos, "tos-lab-9.volces.com"),
        ] {
            let mut b = Browser::default();
            let region = provider.resolve("lab-9");
            let second = provider.resolve("lab-10");
            let selection = [region.clone(), second.clone()];
            let id = b.save_account(None, provider, "Lab", &selection).unwrap();
            assert_eq!(
                b.account(id)
                    .config(region.clone())
                    .unwrap()
                    .endpoint(provider),
                expected
            );
            b.save_endpoint(id, &region, expected, None).unwrap();
            b.save_endpoint(id, &second, "proxy.example.com:9443", None)
                .unwrap();
            b.add_bucket(id, region.clone(), "first").unwrap();
            b.add_bucket(id, second.clone(), "second").unwrap();
            b.save_account(Some(id), provider, "Lab", std::slice::from_ref(&region))
                .unwrap();
            let (mut restored, notice) =
                restore_browser(vec![b.account(id).record()], vec![]).unwrap();
            assert!(notice.is_none());
            assert!(restored.account(id).record().target("second").is_err());
            restored
                .save_account(Some(id), provider, "Lab", &selection)
                .unwrap();
            let saved = restored.account(id).record();
            assert!(!saved.s3_compatible);
            assert_eq!(
                saved.target("first").unwrap().endpoint,
                format!("https://{expected}")
            );
            assert_eq!(
                saved.target("second").unwrap().endpoint,
                "https://proxy.example.com:9443"
            );
        }
    }

    #[test]
    fn restore_distinguishes_unreadable_accounts_from_first_launch() {
        let (empty, notice) = restore_browser(vec![], vec![]).unwrap();
        assert!(empty.accounts.is_empty() && empty.current().is_none() && notice.is_none());

        let mut draft = Browser::default();
        let id = draft
            .save_account(None, Provider::Tos, "Saved", &[BEIJING])
            .unwrap();
        draft.add_bucket(id, BEIJING, "shared").unwrap();
        let saved = draft.account(id).record();
        let mut unknown = Account::new("Other".into(), Provider::Tos);
        unknown.regions = saved.regions.clone();
        unknown.regions[0].code = "bad/region".into();
        assert!(restore_browser(vec![unknown.clone()], vec![]).is_err());

        let favorites = [&unknown, &saved].map(|a| Favorite {
            account: a.id.clone(),
            bucket: "shared".into(),
            prefix: "data/".into(),
        });
        let (browser, notice) =
            restore_browser(vec![unknown, saved.clone()], favorites.into()).unwrap();
        assert!(notice.unwrap().contains("bad/region"));
        assert_eq!(browser.accounts.len(), 1);
        assert_eq!(browser.account(AccountId(0)).id, saved.id);
        assert_eq!(
            browser.favorites,
            [Location::new(AccountId(0), "shared", "data/")]
        );
        assert_eq!(
            browser.current().unwrap().loc,
            Location::new(AccountId(0), "shared", "")
        );
    }
}
