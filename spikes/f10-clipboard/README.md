# F10 clipboard spike (UNVERIFIED-BY-AGENT)

Requirement (NOX spec §1.4 F10): `clipboard` crate behavior on **headless Linux**.

- Crate name verified: `cargo search clipboard` -> `clipboard = "0.5.0"`.
- **Not tested**: this agent runs on **Windows only**; headless-Linux (no X11/Wayland) cannot be exercised.
- Spike source intentionally NOT committed as if working; no API signature invented.
- **Safe default (per spec): write the manual-paste prompt FILE only; clipboard is best-effort convenience; never required.**
