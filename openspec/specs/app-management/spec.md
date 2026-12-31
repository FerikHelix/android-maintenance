# app-management Specification

## Purpose

Lets the user review the apps installed on the selected phone, remove unwanted user apps, and reversibly debloat preinstalled system apps for the current user without needing root.

## Requirements

### Requirement: App inventory with type labels
The system SHALL list the packages on the selected device, showing each package name and whether it is a user-installed app or a system app, and SHALL separately identify system apps that were debloated for the current user and are restorable. The inventory SHALL be refreshed on request.

#### Scenario: Inventory shows both app types
- **WHEN** the user opens the app manager on a connected device
- **THEN** active packages are listed with package name and a user or system label

#### Scenario: Debloated app is restorable
- **WHEN** a system app has been removed for the current user but its package still exists on the device as an uninstalled system package
- **THEN** the app manager lists it as restorable rather than as an active app

#### Scenario: Inventory query fails
- **WHEN** the package listing command fails
- **THEN** the app manager shows the error and offers to retry instead of displaying an empty success state

### Requirement: Search and filter apps
The user SHALL be able to filter the app list by a case-insensitive package-name substring and by type (all, user, system, or restorable). The filter SHALL combine both criteria and the screen SHALL show the active filter and the number of matching apps.

#### Scenario: Substring filter
- **WHEN** the user enters `chrome` as the search text
- **THEN** only apps whose package name contains `chrome` case-insensitively remain visible, and the count matches

#### Scenario: Type filter with search
- **WHEN** the user searches for `google` and filters by the system type
- **THEN** only system apps whose package name contains `google` are listed

#### Scenario: No matches
- **WHEN** the active search and type filter match no apps
- **THEN** the list area says that no apps match and shows that the inventory itself is not empty

### Requirement: Uninstall user app with confirmation
The user SHALL be able to uninstall a user-installed app only after confirming a dialog that names the package and warns that the app and its data will be removed and cannot be undone by the app. On cancellation no device change occurs. System apps SHALL NOT be offered this standard uninstall.

#### Scenario: Confirmed user app uninstall
- **WHEN** the user confirms uninstalling a user app
- **THEN** the app issues the uninstall for that package on the selected device, reports success, and removes it from the active list

#### Scenario: Cancelled uninstall
- **WHEN** the user dismisses the uninstall confirmation
- **THEN** no uninstall command is run and the app list is unchanged

#### Scenario: Uninstall fails
- **WHEN** the device rejects the uninstall command
- **THEN** the app reports the failure with the device's message and keeps the app in the active list

#### Scenario: System app has no standard uninstall
- **WHEN** the user selects a system app
- **THEN** the standard uninstall action is unavailable and the reversible debloat action is offered instead

### Requirement: Reversible system app debloat
The user SHALL be able to debloat a system app for the current user after confirming a dialog that names the package and explains that the app is removed for this user only and can be restored later. The operation SHALL NOT require root and SHALL NOT attempt to remove the package for other users or from the system image.

#### Scenario: Confirmed debloat
- **WHEN** the user confirms debloating a system app
- **THEN** the app removes that package for the current user, reports success, and moves the app to the restorable list

#### Scenario: Cancelled debloat
- **WHEN** the user dismisses the debloat confirmation
- **THEN** no debloat command is run and the app remains active

#### Scenario: Debloat fails
- **WHEN** the device rejects the debloat command
- **THEN** the app reports the failure with the device's message and the app stays in its previous active state

### Requirement: Restore debloated app
The user SHALL be able to restore a listed restorable app after confirming the action. A successful restore SHALL move the app back to the active system app list; a failed restore SHALL leave it in the restorable list and show the device's error message.

#### Scenario: Confirmed restore
- **WHEN** the user confirms restoring a debloated system app
- **THEN** the app reinstalls the existing system package for the current user, reports success, and shows the app as an active system app

#### Scenario: Restore fails
- **WHEN** the device rejects the restore command
- **THEN** the app reports the failure with the device's message and keeps the app in the restorable list
