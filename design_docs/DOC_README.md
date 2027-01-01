# Wgpu-scry documentation

Rust policy (2026-12-31): qualify the shared Rust 1.101 minimum and the working compiler separately. Canonical policy: `mere/design_docs/2026-08-12_family_composition_thesis_brief.md`, section "Shared Rust toolchain and minimum version".

This is the canonical index for active documentation in this repository.

## Working principles

- Keep compile coverage, imported-resource shape, pixel correctness, and
  headed hardware receipts as separate claims.
- A DOM/title change and imported-frame count do not prove final static pixel
  freshness; coalesced capture notifications must account for queued samples.
- On Windows, verify callback changes through both the ordered event API and
  the legacy per-kind readers, using separate runs. Never rebuild callback
  order by draining each kind in turn.
- Scrying owns system-webview adaptation and frame production. The host owns
  windowing, embedding, navigation policy, storage policy, and fallback choice.
- Keep the feature-selected wgpu row identical to the host row and re-export
  the selected types at the public boundary.
- Headed Linux preflights verify current runner-owned active Wayland sessions;
  never retain a logind session number as a durable hardware identity.
- Publish and tag the exact source being described. Once a crate version is on
  crates.io, later public API work receives a new version.
- Treat `README.md`, `scrying/README.md`, and `docs/parity-matrix.md` as current
  public guidance and reconcile them when a platform receipt changes.
- Scry depends on Graft for native import and on nothing above it. Cue's
  `cue-scry` adapter consumes Scry. Cite `wgpu-cue/docs/contract.md` for the
  shared host contract and the Graft and Weld plans for what they own; do not
  restate them here.
- A phase spec or record whose work has landed is archived once its open
  points are in the improvement backlog. Active docs state current design.

## Active documents

- [Documentation policy](DOC_POLICY.md): shared documentation rules and the Wgpu-scry local addendum.
- [Backend parity and stability receipt](archive_docs/receipts/2026-12-04_backend-parity-and-stability_plan_receipts.md): Windows WebView2 ten-minute process-tree stress result.
- [Platform ceilings and parity roadmap](2026-05-07_platform_ceilings.md): per-platform ceilings, the cross-platform parity matrix, GPU sync per backend, the `native_frame` split between Scry and Graft, and macOS diagnostics evidence with unresolved Intel cadence. Revised 2026-12-08 against scrying 0.8.1.
- [Backend parity and stability plan](2026-12-04_backend-parity-and-stability_plan.md): registry-only capped dependencies, wgpu 30 alignment, tested parity answers, and per-backend ten-minute resource stress gates.
- [Frame transfer policy plan](2026-12-05_frame-transfer-plan.md): producer-level GPU-only, CPU-only, and preferred-GPU/CPU-fallback choices with backward-compatible import APIs and per-backend runtime acceptance.
- [Browser-class parity checklist](2026-05-09_browser_parity_checklist.md): concrete browser capability and verification matrix, reconciled December 5 against native Linux probes; evidence scope revised 2026-12-08 for 0.8.0.
- [WKWebView SPI evaluation](2026-05-09_spi_evaluation.md): private-API research and public-API stop lines for macOS.
- [Windows WebView2 integration target](2026-05-11_windows_webview2_target.md): Windows composition, capture, and input target shape; touch marked Partial and frame transfer routes noted 2026-12-08.
- [Phase 4 strategy](2026-05-15_phase4_strategy.md): the Vulkan DMABUF/WPE and WebKitGTK 6.0 arcs, both complete. Its per-item landing checklist and the October 5 session-preflight repair are the current record; the plan text above the checklist is marked historical.
- [WPE bindings decision](2026-05-20_phase4b_wpe_bindings_decision.md): standing decision. Inline FFI in-tree over the WPEPlatform headless API; no published bindings crate.
- [Improvement backlog](2026-06-28_improvement_backlog.md): open library work, follow-ups carried from the archived phase records, Cue, Inker and Turnstone consumer gates. Revised 2026-12-08 for 0.8.0.

## Archived documents

Landed plans retired under `archive_docs/2026-11-01/` (move, not delete; each carries a
status header citing its commits). Open follow-ups live in the active documents above
and in `wgpu-graft/design_docs/2026-11-01_triplet_release_plan.md` (disjoint-fd
multi-plane and YUV/ycbcr import, item P6).

- [WPE producer implementation plan](archive_docs/2026-11-01/2026-05-20_phase4c2_implementation_plan.md): Phase 4c.2 implementation phases and gates.
- [Navigation and resize plan](archive_docs/2026-11-01/2026-06-03_phase4c3_implementation_plan.md): Phase 4c.3 implementation gates.
- [Multi-plane DCC plan](archive_docs/2026-11-01/2026-06-04_phase4a_x_multiplane_dcc_plan.md): implementation strategy for multi-plane compressed imports.
- [Interactive input plan](archive_docs/2026-11-01/2026-06-04_phase4c4_implementation_plan.md): Phase 4c.4 input MVP gates.
- [WPE to Vulkan round-trip plan](archive_docs/2026-11-01/2026-06-04_wpe_to_vulkan_roundtrip_plan.md): end-to-end import-test strategy.

Landed phase records retired under `archive_docs/2026-12-08/` (move, not
delete; each carries an archive note). Their open points are in the
improvement backlog, section "Carried from the archived phase records".

- [Windows producer decomposition plan](archive_docs/2026-12-08/2026-05-12_windows_decomposition_plan.md): separation of reusable WebView2 production from the demo host, and the bounded WGC queue repair shipped in 0.7.2.
- [Linux WebKitGTK phase 2a](archive_docs/2026-12-08/2026-05-14_linux_webkitgtk_phase_2a.md): WebKitGTK 4.1 baseline and the three-backend Linux decision.
- [WPE platform producer](archive_docs/2026-12-08/2026-05-20_phase4c_wpe_platform_producer.md): Phase 4c.2 spec for the headless WPEPlatform producer and DMABUF seam.
- [WPE producer retrospective](archive_docs/2026-12-08/2026-06-03_phase4c2_retrospective.md): findings from the Phase 4c.2 implementation.
- [Navigation and resize record](archive_docs/2026-12-08/2026-06-03_phase4c3_navigation_resize.md): Phase 4c.3 spec; navigation landed, resize did not ship as designed.
- [Multi-plane DCC import](archive_docs/2026-12-08/2026-06-04_phase4a_x_multiplane_dcc_import.md): shared-fd multi-plane import, since moved into Graft.
- [Interactive input record](archive_docs/2026-12-08/2026-06-04_phase4c4_input_mvp.md): Phase 4c.4 WPE keyboard, pointer and scroll path.
- [WPE to Vulkan round-trip record](archive_docs/2026-12-08/2026-06-04_wpe_to_vulkan_roundtrip.md): integration-test harness and hardware findings.
- [WPE script-message bridge](archive_docs/2026-12-08/2026-06-05_phase4c5a_script_message.md): Phase 4c.5.a implementation.
- [WPE cookies](archive_docs/2026-12-08/2026-06-05_phase4c5b_cookies.md): Phase 4c.5.b implementation.

## Moved receipts

The `docs/receipts/` folders moved to `Code/testing/wgpu-scry/receipts/` on 2026-12-12
(Mark's ruling: run evidence stays out of the public tree). The
[index](archive_docs/receipts/moved_receipts.json) lists every file with its
size, sha256 and git blob. Links into them are permalinks to `76e40c9`, the last
commit that holds them; archived plans keep the old paths.

## Maintainer-owned description

[PROJECT_DESCRIPTION.md](PROJECT_DESCRIPTION.md) is reserved for the
maintainer and has not yet been created. The root [README](../README.md)
remains the public project description until the maintainer supplies it.
