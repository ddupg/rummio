use futures_util::TryStreamExt;
use http::{Method, Request, Response};
use opendal::{Buffer, HttpBody, HttpTransport, HttpTransporter};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Usage {
    pub logical_lists: u64,
    pub logical_stats: u64,
    pub logical_reads: u64,
    pub lists: u64,
    pub heads: u64,
    pub gets: u64,
    pub retries: u64,
    pub bytes: u64,
    pub operator_hits: u64,
    pub first_batch: Option<Duration>,
    pub last_status: Option<u16>,
}

#[derive(Clone)]
pub struct Meter {
    started: Instant,
    byte_limit: u64,
    usage: Arc<Mutex<Usage>>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            byte_limit: u64::MAX,
            usage: Default::default(),
        }
    }
}
impl Meter {
    pub fn limited(byte_limit: u64) -> Self {
        Self {
            byte_limit,
            ..Self::default()
        }
    }
    pub fn reset_page(&self) {
        *self.usage.lock().unwrap() = Usage::default();
    }
    pub fn usage(&self) -> Usage {
        *self.usage.lock().unwrap()
    }
    pub fn operator_hit(&self) {
        self.update(|u| u.operator_hits += 1);
    }
    pub fn first_batch(&self) {
        self.update(|u| {
            u.first_batch.get_or_insert_with(|| self.started.elapsed());
        });
    }
    pub(crate) fn update(&self, update: impl FnOnce(&mut Usage)) {
        update(&mut self.usage.lock().unwrap());
    }
    pub(crate) fn wrap(&self, inner: HttpTransporter) -> HttpTransporter {
        HttpTransporter::new(Transport {
            inner,
            meter: self.clone(),
        })
    }
}

struct Transport {
    inner: HttpTransporter,
    meter: Meter,
}

impl HttpTransport for Transport {
    async fn fetch(&self, req: Request<Buffer>) -> opendal::Result<Response<HttpBody>> {
        let list = req
            .uri()
            .query()
            .unwrap_or_default()
            .split('&')
            .any(|q| q.starts_with("list-type=") || q.starts_with("max-keys="));
        self.meter.update(|u| match *req.method() {
            Method::HEAD => u.heads += 1,
            Method::GET if list => u.lists += 1,
            Method::GET => u.gets += 1,
            _ => {}
        });
        let response = self.inner.fetch(req).await?;
        self.meter
            .update(|u| u.last_status = Some(response.status().as_u16()));
        let meter = self.meter.clone();
        Ok(response.map(move |body| {
            body.map_inner(move |stream| {
                Box::new(stream.and_then(move |buf| {
                    let mut usage = meter.usage.lock().unwrap();
                    usage.bytes = usage.bytes.saturating_add(buf.len() as u64);
                    std::future::ready(if usage.bytes > meter.byte_limit {
                        Err(opendal::Error::new(
                            opendal::ErrorKind::RateLimited,
                            "Response exceeds the read budget.",
                        ))
                    } else {
                        Ok(buf)
                    })
                }))
            })
        }))
    }
}
