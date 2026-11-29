# ADR-0022 · Keep older versions out of the databases with a layout version

- **Date**: 2026-11-28
- **Status**: Accepted
- **Related**: ADR-0021

The main database and the screen memory database each keep a layout version in their own one-row table `downgrade_guard`. A layout change that older versions cannot read adds 1 to that database's version, and a version of Hindsight that finds a higher number than its own does not open the database and writes nothing to it: for the main database it shows a dialog and quits, and for the memory database the notice at the top of the window says why. The table also keeps `app_version`, the version of Hindsight that first moved the database to that layout version, and the dialog and the notice ask the user to update to that version or later.

The main database starts at 0, and the memory database at 1, the layout of ADR-0021. Versions released before this decision do not check the table, so going back to them is still not supported. `user_version` is not used, because those versions write 5 into the memory database's `user_version` at every start, and the main database's `schema_version` is not used, because most of its migrations do not stop older versions from reading it.
