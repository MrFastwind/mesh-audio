Status: done
Updated: 2026-12-28

# BT quality handoff and shared BT device info

- BT_INFO 0x12 shares BT endpoint MAC + up to 63-byte display name on link change
  and to newly trusted peers.
- New gateway reuses old gateway's shared BT endpoint in GATEWAY_CLAIM and connects
  it; old gateway disconnects on adopting higher epoch.
- Low BT quality threshold 30%: AUTO challenger with strictly better score qualifies
  after dwell with margin/cooldown bypassed.
- FFI ABI v12: ebt_set_bt_device_info; Linux --bt-name optional (fallback `BT <MAC>`).
- Android JNI exposes setBtDeviceInfo and resolves real remote Bluetooth device name on start/connect.
- Tests: low-quality handoff bypasses cooldown; shared BT info switches endpoint and
  calls bt_connect on new gateway/disconnects old gateway.
- Docs updated for protocol/API/packet/UI/Android service/PlayerCtl.
