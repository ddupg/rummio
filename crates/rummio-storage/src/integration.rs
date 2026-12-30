use super::*;
use http::{Request, Response};
use opendal::{Buffer, HttpBody, HttpTransport, HttpTransporter, OperationContext};
use opendal_http_transport_reqwest::ReqwestTransport;

// Keep HTTP confined to the disposable loopback service. Use the production
// builder and preserve the signed authority, path, query and headers.
struct Loopback(ReqwestTransport);
const AUTHORITY: &str = "127.0.0.1:19047";

impl HttpTransport for Loopback {
    async fn fetch(&self, mut req: Request<Buffer>) -> opendal::Result<Response<HttpBody>> {
        assert_eq!(req.uri().authority().unwrap().as_str(), AUTHORITY);
        let path = req.uri().path_and_query().unwrap();
        *req.uri_mut() = format!("http://{AUTHORITY}{path}").parse().unwrap();
        self.0.fetch(req).await
    }
}

fn local(secret: &str) -> Store {
    let target = Target {
        provider: Provider::S3,
        region: "us-east-1".into(),
        endpoint: AUTHORITY.into(),
        bucket: "rummio-integration".into(),
    };
    let credentials =
        Credentials::new("rummio-local".into(), secret.into(), String::new()).unwrap();
    let store = Store::open(&target, &credentials).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap();
    let ctx = OperationContext::new().with_http_transport(HttpTransporter::new(Loopback(
        ReqwestTransport::new(client),
    )));
    Store(store.0.with_context(ctx), Meter::default())
}

#[tokio::test]
#[ignore = "requires the local RustFS service"]
async fn rustfs_round_trip() {
    let store = local("local-test-only-0000");
    let special = " 子 #+%2F ";
    let fixture = store.0.clone();
    futures_util::stream::iter((0..257).map(Ok::<_, opendal::Error>))
        .try_for_each_concurrent(8, |i| {
            let fixture = fixture.clone();
            async move {
                fixture.write(&format!("data/file-{i:03}"), "item").await?;
                Ok(())
            }
        })
        .await
        .unwrap();
    fixture
        .write(&format!("data/{special}"), "fixture")
        .await
        .unwrap();
    fixture.write("data/sub/item", "nested").await.unwrap();

    let meter = Meter::default();
    let store = store.measured(meter.clone());
    let mut pages = store.list("data/").await.unwrap();
    let mut entries = pages.next(40).await.unwrap();
    assert_eq!(entries.len(), 40);
    assert_eq!(meter.usage().lists, 1);
    while !pages.finished() {
        entries.extend(pages.next(128).await.unwrap());
    }
    assert_eq!(entries.len(), 259);
    assert!(entries.iter().any(|r| r.name == "sub/"));
    assert!(entries.iter().any(|r| r.name == special));
    let u = meter.usage();
    assert_eq!((u.lists, u.heads, u.gets), (2, 0, 0));
    assert!(u.bytes > 0);
    let props = store.stat(&format!("data/{special}")).await.unwrap();
    assert_eq!(props.size, 7);
    assert_eq!(meter.usage().heads, 1);
    assert!(
        store
            .list("missing/")
            .await
            .unwrap()
            .next(10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.stat("data//file").await, Err(Error::LossyKey));
    assert_eq!(
        local("invalid-fixture-key")
            .list("data/")
            .await
            .unwrap()
            .next(1)
            .await,
        Err(Error::Denied)
    );
}

#[tokio::test]
#[ignore = "requires explicit read-only TOS test credentials and a nonempty test folder"]
async fn live_tos_read_only() {
    let var = |name: &str| std::env::var(name).expect("missing test setting");
    let region = var("RUMMIO_TEST_REGION");
    let target = Target {
        endpoint: format!("tos-{region}.volces.com"),
        region,
        bucket: var("RUMMIO_TEST_BUCKET"),
        provider: Provider::Tos,
    };
    let credentials =
        Credentials::new(var("RUMMIO_TEST_AK"), var("RUMMIO_TEST_SK"), String::new()).unwrap();
    let meter = Meter::default();
    let store = Store::open(&target, &credentials)
        .unwrap()
        .measured(meter.clone());
    let prefix = var("RUMMIO_TEST_PREFIX");
    let page = store.list(&prefix).await.unwrap().next(40).await.unwrap();
    let object = page
        .iter()
        .find(|r| r.size.is_some())
        .expect("expected a file");
    let meta = store
        .stat(&format!("{prefix}{}", object.name))
        .await
        .unwrap();
    assert_eq!(object.size, Some(meta.size));
    assert_eq!(meter.usage().gets, 0);
    println!("entries={} usage={:?}", page.len(), meter.usage());
}
