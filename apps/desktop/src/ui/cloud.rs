use super::*;
use crate::{
    browser::CloudAccount,
    regions::{Bucket, RegionConfig},
    strings,
};
use rummio_core::{Account, Client, Credentials, Source, State};

impl CloudAccount {
    fn record(&self) -> Account {
        let mut account = Account::new(self.name.clone(), self.provider);
        if let Some((id, revision)) = &self.binding {
            account.id = id.clone();
            account.revision = *revision;
        }
        account.regions = self
            .regions
            .iter()
            .map(|r| rummio_core::Region {
                code: r.region.code.into(),
                enabled: r.enabled,
                network: r.network,
                custom_endpoint: r.custom_endpoint.clone(),
                discover: r.discover,
            })
            .collect();
        account.buckets = self
            .buckets
            .iter()
            .map(|b| rummio_core::Bucket {
                name: b.name.clone(),
                region: b.region.code.into(),
                manual: b.manual,
            })
            .collect();
        account
    }

    fn from_record(a: Account) -> Result<Self, String> {
        let lookup = |code: &str| {
            a.provider
                .regions()
                .iter()
                .copied()
                .find(|r| r.code == code)
                .ok_or_else(|| format!("{} {code}", strings::UNKNOWN_REGION))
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
            binding: Some((a.id, a.revision)),
            provider: a.provider,
            name: a.name,
            regions,
            buckets,
            list_denied: false,
        })
    }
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
            .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((client, accounts, favorites, catalog)) => {
                        this.cloud = Some(client);
                        this.catalog = catalog;
                        for account in accounts {
                            match CloudAccount::from_record(account) {
                                Ok(a) => this.browser.accounts.push(a),
                                Err(e) => this.notice = Some(e),
                            }
                        }
                        if this.browser.accounts.iter().any(|a| a.binding.is_some()) {
                            this.browser.favorites.clear();
                        }
                        for fav in favorites {
                            if let Some(index) = this.browser.accounts.iter().position(|a| {
                                a.binding.as_ref().is_some_and(|(id, _)| *id == fav.account)
                            }) {
                                this.browser.favorites.push(Location::new(
                                    AccountId(index),
                                    &fav.bucket,
                                    &fav.prefix,
                                ));
                            } else {
                                this.notice = Some(strings::MISSING_FAVORITE.into())
                            }
                        }
                        if this.browser.accounts.len() > 3
                            && this.browser.tabs.len() == 3
                            && this.browser.active == 0
                            && this.browser.current().back.is_empty()
                            && this.editor.is_none()
                        {
                            this.collapsed.extend([
                                AccountId::DEV,
                                AccountId::PRODUCTION,
                                AccountId::ARCHIVE,
                            ]);
                            if let Some(loc) =
                                this.browser.accounts.iter().enumerate().skip(3).find_map(
                                    |(i, a)| {
                                        a.regions.iter().find_map(|r| {
                                            a.visible_buckets(r)
                                                .next()
                                                .map(|b| Location::new(AccountId(i), &b.name, ""))
                                        })
                                    },
                                )
                            {
                                this.browser.add(loc);
                                this.browser.tabs.drain(..3);
                                this.browser.active = 0;
                                this.browser.pair = None;
                            }
                        }
                    }
                    Err(error) => this.notice = Some(error.to_string()),
                }
                cx.notify();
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
        let id = match editor.mode {
            Edit::Account(existing, provider) => {
                draft.save_account(existing, provider, &value, &editor.regions)?
            }
            Edit::Network(id, region) => {
                draft.save_network(id, region, editor.network, &value, editor.discover)?;
                id
            }
            Edit::Bucket(id, region) => {
                draft.add_bucket(id, region, &value)?;
                let mut loc = draft.current().loc.clone();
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
        if id.0 <= AccountId::ARCHIVE.0 {
            self.saved(id, current, open, window, cx);
            return Ok(());
        }
        let client = self.cloud.clone().ok_or(strings::STATE_UNAVAILABLE)?;
        let credentials = if let Some(inputs) = &editor.secrets {
            let [ak, sk, token] = inputs.each_ref().map(|e| e.read(cx).value().to_string());
            if current.binding.is_some() && ak.is_empty() && sk.is_empty() && token.is_empty() {
                None
            } else {
                Some(Credentials::new(ak, sk, token).map_err(|e| e.to_string())?)
            }
        } else {
            None
        };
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
            self.collapsed
                .extend([AccountId::DEV, AccountId::PRODUCTION, AccountId::ARCHIVE]);
        } else {
            let live = current.binding.is_some();
            self.browser.accounts[id.0] = current;
            if live {
                for tab in &mut self.browser.tabs {
                    if tab.loc.account == id {
                        tab.refresh();
                    }
                }
            }
        }
        self.discovery.remove(&id);
        if open.is_none() {
            self.discover(id, cx);
        }
        if let Some(loc) = open {
            if let Some(region) = self.browser.region(&loc) {
                self.folded_regions.remove(&(id, region));
            }
            self.browser.open(loc);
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
            } else if self.browser.accounts[tab.loc.account.0].binding.is_some()
                && (tab.request.is_some() || matches!(tab.listing, Listing::Objects(_)))
            {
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
            let Some((id, revision)) = &account.binding else {
                continue;
            };
            let source = Source {
                account: id.clone(),
                revision: *revision,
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
        let (Some(binding), Some(client)) = (account.binding.clone(), self.cloud.clone()) else {
            return;
        };
        self.discovery.insert(id, Discovery::Loading);
        let (name, revision) = binding.clone();
        let work = tokio::spawn(async move { client.discover(name, revision).await });
        cx.spawn(async move |this, cx| {
            let result = work
                .await
                .unwrap_or(Err(rummio_core::Error::Stopped))
                .map_err(|e| e.to_string())
                .and_then(CloudAccount::from_record);
            let _ = this.update(cx, |this, cx| {
                if this.browser.account(id).binding.as_ref() != Some(&binding) {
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
        let loc = self.browser.current().loc.clone();
        let Some((account, _)) = self.browser.account(loc.account).binding.clone() else {
            self.browser.favorite(loc);
            return;
        };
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
        let tab = self.browser.current();
        let name = tab.selected_name();
        if name.is_empty() && tab.loc.prefix.is_empty() {
            return None;
        }
        let (account, revision) = self.browser.account(tab.loc.account).binding.clone()?;
        Some(Target {
            source: Source {
                account,
                revision,
                bucket: tab.loc.bucket.clone(),
            },
            key: format!("{}{}", tab.loc.prefix, name),
        })
    }

    pub(super) fn data_target(&self) -> Option<(Target, rummio_core::Format)> {
        let detected = self.browser.current().detected()?;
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
        let tab = self.browser.current_mut();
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
                    let tab = this.browser.current_mut();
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
        self.browser.current_mut().io = meter.clone();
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
