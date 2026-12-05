mod common;

use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn the_vendored_scripts_and_styles_are_served(app: Application) {
    for (path, content_type, marker) in [
        ("cookieconsent.umd.js", "javascript", "CookieConsent 3.3.0"),
        ("cookieconsent.css", "text/css", "--cc-"),
        ("iframemanager.js", "javascript", "iframemanager v1.3.0"),
        ("iframemanager.css", "text/css", ""),
    ] {
        let response = app.get(format!("/vendor/cookieconsent/{path}")).await;
        response.assert_ok();
        let header = response.header("content-type").unwrap_or_default().to_owned();
        assert!(header.contains(content_type), "{path}: {header}");
        assert!(response.text().contains(marker), "{path} lacks {marker}");
    }
}

#[laravel::test(app = common::create)]
async fn unknown_assets_are_not_found(app: Application) {
    app.get("/vendor/cookieconsent/missing.js").await.assert_status(404);
}
