/// Removes the Accessibility entry of the app with this bundle identifier, then requests access again.
pub fn repair_with(
    identifier: &str,
    reset: impl FnOnce(&str, &[&str]) -> Result<(), String>,
    request: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    reset("/usr/bin/tccutil", &["reset", "Accessibility", identifier])?;
    request()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repairs_only_the_running_copy_then_requests_its_access() {
        let order = std::cell::RefCell::new(vec![]);
        repair_with(
            "app.conch.other",
            |program, args| {
                assert_eq!(program, "/usr/bin/tccutil");
                assert_eq!(args, ["reset", "Accessibility", "app.conch.other"]);
                order.borrow_mut().push("reset");
                Ok(())
            },
            || {
                order.borrow_mut().push("request");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*order.borrow(), vec!["reset", "request"]);
    }
    #[test]
    fn failed_reset_does_not_request_permission() {
        let requested = std::cell::Cell::new(false);
        assert_eq!(
            repair_with(
                "app.conch.other",
                |_, _| Err("Reset failed".into()),
                || {
                    requested.set(true);
                    Ok(())
                }
            )
            .unwrap_err(),
            "Reset failed"
        );
        assert!(!requested.get());
    }
}
