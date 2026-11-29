# Main-window maximization and fluid page widths

Refs #345.

## Problem

The main window is resizable but capped at 960px wide and 820px tall, with maximization
disabled. Windows startup fitting reapplies a maximum size. Page-level width caps then
prevent reports from using a wider window even after those native restrictions are removed.

## Behavior

- Enable native maximize/restore and remove the maximum dimensions in the shared and
  macOS window configurations. Preserve the default and minimum window dimensions.
- Keep Windows startup fitting for accessibility text scaling and small monitors, but
  only set the initial size, minimum size and WebView zoom.
- Add a maximize/restore button beside minimize and close. macOS continues to use its
  native titlebar controls.
- Observe native resize events and query the actual maximized state. Synchronize the
  button label/icon and remove the page-shell corner radius while maximized.
- Ignore stale asynchronous state reads and remove listeners on unmount, including
  subscriptions whose promises resolve after unmount.
- Remove outer page-width caps. Existing padding, font sizes, sidebar width, nested
  component constraints and scrolling behavior remain in use.

```mermaid
flowchart LR
  Button[Maximize or restore button] --> Native[Tauri window]
  OS[OS controls and titlebar actions] --> Native
  Native --> Resize[Resize event]
  Resize --> Read[Read isMaximized]
  Read --> State[Current React state]
  State --> Icon[Button label and icon]
  State --> Corners[Shell corner radius]
```

## Layout trade-off for review

This implementation uses fluid outer widths consistently for reports, history, settings,
categories, devices and chat. Charts and lists gain useful space, but wide settings forms
and chat can create longer reading lines. A separate reading-width policy is a possible
follow-up if the maintainer prefers it. This change does not add a preference or increase
font sizes when the window grows. Custom themes can still impose their own CSS constraints.

## Permissions and data

Add only `core:window:allow-toggle-maximize` to the capability scoped to `main`.
The existing window/event permissions cover state queries and resize subscriptions.
No capability is granted to plugin windows, and CSP is unchanged. No stored data,
migration, synchronization, network request or dependency changes are required.

## Verification and limits

The browser fixture mounts the real AppLayout and pages with the web demo's synthetic
data and a controlled window API. It covers maximize/restore, OS-initiated state changes,
out-of-order reads, listener cleanup and fluid widths at two viewport sizes. This proves
frontend behavior, not native OS behavior. Windows native maximize/restore and page resizing
have also been manually tested in a local build. macOS and Linux native behavior still
need platform verification; their status is stated in the PR.

The weekly-duration text fix is tracked separately in PR #346 and is not included here.
