Status: done
Updated: 2026-12-24

# Define API, protocol, and packet format

Freeze the contracts before writing platform code.

## Scope

- Local Manager API between core logic and platform adapters.
- Protocol behavior for discovery, heartbeat, gateway election, handoff, and audio streaming.
- Packet format with exact byte offsets and validation rules.
- Railroad diagrams for protocol/packet grammar.

## Acceptance

- [x] `docs/api.md` defines lifecycle, events, callbacks, and state/role contracts.
- [x] `docs/protocol.md` defines control and data plane behavior.
- [x] `docs/packet-format.md` defines packet header and payload layouts.
- [x] Railroad diagrams are Mermaid `railroad-ebnf-beta` files in `docs/railroad/`.
- [x] API, protocol, and packet docs agree on field names and defaults.
