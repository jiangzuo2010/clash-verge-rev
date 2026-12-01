use super::EnterpriseState;
use crate::core::{CoreManager, handle, proxy_control, validate::ValidationOutcome};
use anyhow::Result;
use clash_verge_logging::{Type, logging};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const BUSY_RETRY_DELAY: Duration = Duration::from_millis(500);
const BUSY_RETRIES: usize = 20;

/// Clearing the OS proxy also turns off one the user set, so do it only while the proxy may be ours.
/// Starts true because a crashed run can leave ours behind.
static PROXY_MAY_BE_OURS: AtomicBool = AtomicBool::new(true);

pub async fn apply_enterprise_runtime_state(state: &EnterpriseState) -> Result<()> {
    if !state.config.enabled {
        PROXY_MAY_BE_OURS.store(true, Ordering::SeqCst);
        let outcome = update_config_when_idle().await?;
        if !outcome.is_valid() {
            anyhow::bail!("{outcome}");
        }
        apply_system_proxy_state().await?;
        handle::Handle::refresh_clash();
        return Ok(());
    }

    if state.has_direct_policy() {
        clear_our_proxy().await?;
        CoreManager::global().stop_core().await?;
        handle::Handle::refresh_clash();
        return Ok(());
    }

    if state.needs_proxy() {
        PROXY_MAY_BE_OURS.store(true, Ordering::SeqCst);
        let outcome = update_config_when_idle().await?;
        if !outcome.is_valid() {
            // Busy and Skipped say nothing about the policy, so they must not cut the connection.
            if matches!(outcome, ValidationOutcome::Invalid { .. }) {
                fail_closed().await;
            }
            anyhow::bail!("{outcome}");
        }
        if let Err(err) = apply_system_proxy_state().await {
            fail_closed().await;
            anyhow::bail!(err);
        }
        handle::Handle::refresh_clash();
        return Ok(());
    }

    fail_closed().await;
    Ok(())
}

pub async fn ensure_enterprise_runtime_ready_for_core_start() -> Result<()> {
    let state = EnterpriseState::load().await;
    if !state.config.enabled || state.needs_proxy() {
        PROXY_MAY_BE_OURS.store(true, Ordering::SeqCst);
        return Ok(());
    }

    if state.has_direct_policy() {
        // The run that applied this policy has already cleared its own proxy.
        PROXY_MAY_BE_OURS.store(false, Ordering::SeqCst);
        anyhow::bail!("enterprise policy does not use a proxy");
    }

    fail_closed().await;
    anyhow::bail!("enterprise runtime requires login and a valid policy");
}

async fn update_config_when_idle() -> Result<ValidationOutcome> {
    retry_while_busy(BUSY_RETRY_DELAY, || CoreManager::global().update_config_forced()).await
}

async fn retry_while_busy<F>(delay: Duration, mut update: impl FnMut() -> F) -> Result<ValidationOutcome>
where
    F: Future<Output = Result<ValidationOutcome>>,
{
    for _ in 0..BUSY_RETRIES {
        let outcome = update().await?;
        if outcome != ValidationOutcome::Busy {
            return Ok(outcome);
        }
        tokio::time::sleep(delay).await;
    }
    update().await
}

async fn apply_system_proxy_state() -> Result<()> {
    proxy_control::apply().await?;
    proxy_control::refresh_guard().await?;
    Ok(())
}

async fn clear_our_proxy() -> Result<()> {
    if PROXY_MAY_BE_OURS.load(Ordering::SeqCst) {
        proxy_control::clear().await?;
        PROXY_MAY_BE_OURS.store(false, Ordering::SeqCst);
    }
    Ok(())
}

async fn fail_closed() {
    if let Err(err) = clear_our_proxy().await {
        logging!(warn, Type::Core, "重置企业代理系统代理失败: {}", err);
    }
    if let Err(err) = CoreManager::global().stop_core().await {
        logging!(warn, Type::Core, "停止企业代理核心失败: {}", err);
    }
    handle::Handle::refresh_clash();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn busy_updates_are_retried_a_bounded_number_of_times() -> Result<()> {
        let mut calls = 0;
        let outcome = retry_while_busy(Duration::ZERO, || {
            calls += 1;
            let outcome = if calls < 3 {
                ValidationOutcome::Busy
            } else {
                ValidationOutcome::Valid
            };
            async move { Ok(outcome) }
        })
        .await?;
        assert_eq!((outcome, calls), (ValidationOutcome::Valid, 3));

        calls = 0;
        let outcome = retry_while_busy(Duration::ZERO, || {
            calls += 1;
            async { Ok(ValidationOutcome::Busy) }
        })
        .await?;
        assert_eq!((outcome, calls), (ValidationOutcome::Busy, BUSY_RETRIES + 1));
        Ok(())
    }
}
