# Window layout examples

These images use the web demo's synthetic activity data and the real AppLayout in
`scripts/tests/fixtures/window-layout.tsx`. The fixture controls the window API; these
are browser screenshots, not evidence of native OS maximization.

- `normal-window.png`: 960 x 720 viewport, restored state.
- `maximized-window.png`: 1920 x 1080 viewport, maximized state.

The second image shows the restore icon, square shell corners and report content using
the available width. Font size and sidebar width remain unchanged.

To regenerate with Chrome or Playwright Chromium installed, set
`WINDOW_LAYOUT_SCREENSHOTS=docs/pr/347` and run `npm run test:window-browser`.
