//! The documentation is in the program, and only for people who are signed in. CONTRACT section 41.

use crate::common::*;
use crate::integration::system;
use serde_json::json;

#[tokio::test]
async fn whoever_is_signed_in_reads_the_documents() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let nobody = site.person(&root, "nobody").await;
    let texts = [
        ("pilot", include_str!("../../../../docs/PILOT.md")),
        ("operation", include_str!("../../../../docs/OPERATIONS.md")),
        ("developers", include_str!("../../../../docs/DEVELOPMENT.md")),
        ("contract", include_str!("../../../../docs/CONTRACT.md")),
    ];
    for path in ["/docs", "/docs/pilot", "/docs/none"] {
        site.browser().get(path).await.refused(401, "unauthenticated");
    }
    let list = nobody.get("/docs").await.ok();
    let ids: Vec<&str> = list["items"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap()).collect();
    assert_eq!(ids, texts.map(|(id, _)| id));
    assert!(list["items"][0].get("text").is_none());
    for (id, text) in texts {
        let r = nobody.get(&format!("/docs/{id}")).await;
        assert!(r.header("cache-control").contains("no-store"));
        assert_eq!(r.ok()["text"], text);
    }
    for id in ["none", "PLAN", "..%2FPLAN.md", "audit"] {
        nobody.get(&format!("/docs/{id}")).await.refused(404, "not_found");
    }
    // A key is for data, not for reading guides.
    let machine = system(&site, &root, &a, "admin", json!(["items:read", "reports:read", "audit:read"]), json!({})).await;
    for path in ["/docs", "/docs/contract"] {
        machine.client.get(path).await.refused(403, "key_scope");
    }
}
