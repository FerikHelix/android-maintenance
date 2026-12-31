# Spec Delta

## REMOVED Requirements

- MIUI panel availability and HyperOS gating

## ADDED Requirements

### Requirement: MIUI tab availability and HyperOS gating
The tab bar SHALL include a MIUI tab only for devices classified as MIUI or HyperOS. On MIUI the tab SHALL offer the MIUI Optimization toggle and debloat presets. On HyperOS the tab SHALL show a read-only panel showing the detected HyperOS version and explaining that MIUI-only actions are unavailable, and every MIUI-only action SHALL be disabled and send no device command.

#### Scenario: MIUI device opens the panel
- **WHEN** the user opens the MIUI tab on a device classified as MIUI
- **THEN** the panel shows the MIUI version, region, the MIUI Optimization state, and the debloat preset categories

#### Scenario: HyperOS panel is read-only
- **WHEN** the user opens the MIUI tab on a HyperOS device
- **THEN** the panel shows the HyperOS version and a notice that MIUI-only actions are unavailable, and selecting any MIUI action sends no command to the device

#### Scenario: Non-Xiaomi tab bar
- **WHEN** the selected device is classified as non-Xiaomi
- **THEN** the tab bar does not include a MIUI tab and the MIUI view is unreachable
