# ADR-0022 · Keep older versions out of the memory database with a layout version

- **Date**: 2026-11-28
- **Status**: Accepted
- **Related**: ADR-0021

The screen memory database keeps a layout version in the one-row table `downgrade_guard`. A layout change that older versions cannot read adds 1 to it, and a version of Hindsight that finds a higher number than its own does not open the database and writes nothing to it.

Version 1 is the layout of ADR-0021. Versions released before this decision do not check the table, so going back to them is still not supported; `user_version` is not used, because they write 5 into it at every start.
