//! End-to-end SDK pagination with generated HTTP pages and no network or object data.
use super::*;
use http::{Request, Response};
use opendal::{Buffer, HttpBody, HttpTransport, HttpTransporter, OperationContext};
use std::{
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

struct Directory {
    provider: Provider,
    rows: usize,
    cursor: Arc<AtomicUsize>,
}

impl HttpTransport for Directory {
    async fn fetch(&self, request: Request<Buffer>) -> opendal::Result<Response<HttpBody>> {
        assert_eq!(request.method(), http::Method::GET);
        let start = self.cursor.load(Ordering::Relaxed);
        if start > 0 {
            assert!(
                request
                    .uri()
                    .query()
                    .unwrap()
                    .contains(&format!("continuation-token={start}"))
            );
        }
        let end = (start + 256).min(self.rows);
        assert!(end > start);
        self.cursor.store(end, Ordering::Relaxed);
        let more = end < self.rows;
        let mut page = String::with_capacity(48 * 1024);
        match self.provider {
            Provider::Tos => {
                write!(page,r#"{{"Name":"test-bucket","Prefix":"data/","KeyCount":{},"MaxKeys":256,"IsTruncated":{more},"NextContinuationToken":"{end}","CommonPrefixes":[],"Contents":["#,end-start).unwrap();
                for i in start..end {
                    if i != start {
                        page.push(',');
                    }
                    write!(page,r#"{{"Key":"data/item-{i:08}.bin","Size":17,"LastModified":"2026-12-01T12:30:00.000Z"}}"#).unwrap();
                }
                page.push_str("]}");
            }
            Provider::S3 => {
                write!(
                    page,
                    "<ListBucketResult><Prefix>data/</Prefix><IsTruncated>{more}</IsTruncated>"
                )
                .unwrap();
                if more {
                    write!(page, "<NextContinuationToken>{end}</NextContinuationToken>").unwrap();
                }
                for i in start..end {
                    write!(page,"<Contents><Key>data/item-{i:08}.bin</Key><Size>17</Size><LastModified>2026-12-01T12:30:00.000Z</LastModified></Contents>").unwrap();
                }
                page.push_str("</ListBucketResult>");
            }
        }
        let len = page.len() as u64;
        Ok(Response::builder()
            .status(200)
            .body(HttpBody::new(
                futures_util::stream::iter([Ok(Buffer::from(page.into_bytes()))]),
                Some(len),
            ))
            .unwrap())
    }
}

async fn run(provider: Provider, rows: usize, cancel: bool) {
    let target = Target {
        provider,
        bucket: "test-bucket".into(),
        region: "test-1".into(),
        endpoint: "example.invalid".into(),
    };
    let credentials = Credentials::new("sample".into(), "offline".into(), String::new()).unwrap();
    let cursor = Arc::new(AtomicUsize::new(0));
    let transport = Directory {
        provider,
        rows,
        cursor: cursor.clone(),
    };
    let ctx = OperationContext::new().with_http_transport(HttpTransporter::new(transport));
    let meter = Meter::default();
    let store = Store(
        Store::open(&target, &credentials)
            .unwrap()
            .0
            .with_context(ctx),
        Meter::default(),
    )
    .measured(meter.clone());
    let start = Instant::now();
    let mut pages = store.list("data/").await.unwrap();
    let mut count = pages.next(40).await.unwrap().len();
    let first = start.elapsed();
    assert_eq!(count, 40);
    assert_eq!(meter.usage().lists, 1);
    if cancel {
        drop(pages);
        tokio::task::yield_now().await;
        assert_eq!(cursor.load(Ordering::Relaxed), 256);
        return;
    }
    while !pages.finished() {
        let page = pages.next(256).await.unwrap();
        assert!(page.len() <= 256);
        for row in page {
            assert_eq!(row.name, format!("item-{count:08}.bin"));
            count += 1;
        }
    }
    let usage = meter.usage();
    assert_eq!(count, rows);
    assert_eq!(usage.lists, rows.div_ceil(256) as u64);
    assert_eq!((usage.heads, usage.gets), (0, 0));
    println!(
        "{provider:?} {count} first={first:?} elapsed={:?} lists={} bytes={}",
        start.elapsed(),
        usage.lists,
        usage.bytes
    );
}

#[tokio::test]
async fn cancellation_and_page_boundaries() {
    for provider in [Provider::Tos, Provider::S3] {
        run(provider, 1_000_000, true).await;
        run(provider, 1027, false).await;
    }
}

#[tokio::test]
#[ignore = "release measurement"]
async fn measure_directory() {
    for rows in [100_000, 1_000_000] {
        for provider in [Provider::Tos, Provider::S3] {
            run(provider, rows, false).await;
        }
    }
}
