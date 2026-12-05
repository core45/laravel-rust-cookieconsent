mod common;

#[laravel::test]
async fn the_application_boots_with_the_provider() {
    common::create().boot().await.expect("the application should boot");
}
