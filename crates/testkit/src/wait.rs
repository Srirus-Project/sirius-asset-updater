//! Waiting for what another task or process does.
use std::{future::Future, time::Duration};

/// Asks `probe` every ten milliseconds until it has a value, and panics when that takes longer than `limit`.
pub async fn until<T, F>(limit: Duration, mut probe: impl FnMut() -> F) -> T
where
    F: Future<Output = Option<T>>,
{
    let asking = async {
        loop {
            if let Some(value) = probe().await {
                break value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(limit, asking)
        .await
        .unwrap_or_else(|_| panic!("nothing happened within {limit:?}"))
}

#[tokio::test]
async fn the_first_value_ends_the_wait() {
    let mut asked = 0;
    let probe = || {
        asked += 1;
        let value = (asked > 2).then_some(asked);
        async move { value }
    };
    assert_eq!(until(Duration::from_secs(5), probe).await, 3);
    let never = tokio::spawn(until(Duration::from_millis(1), || async { None::<()> }));
    assert!(never.await.unwrap_err().is_panic());
}
