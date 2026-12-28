Status: done
Updated: 2026-12-28

# Promote eligibility diagnostics

Root cause: Linux daemon can run without `--bt-capable`; TAKE_LEADER was rejected
with Status::State and produced no log or visible UI reason, so Promote appeared broken.

- Core logs exact rejection fields: bt_capable, bt_connected, bt_quality, state.
- STATUS adds `BT_CAPABLE`, `ELIGIBLE`.
- Linux UI disables Promote with tooltip and visible notice when ineligible.
- Command errors persist in notice instead of disappearing on next refresh.
- IPC test checks eligibility fields and state gating.
