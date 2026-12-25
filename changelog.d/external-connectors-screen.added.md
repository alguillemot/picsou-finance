- **External connectors on the Connections page (#1264).** A connector the operator declares is
  listed in its category with an "External" badge, and opens a panel drawn from its manifest:
  sign-in form, second factor by code or by approval in the provider's app, status, sync and
  disconnect. What Picsou asks of a connector is experimental: it may change between two
  releases with no transition period, as long as its documentation says so.
- **External connectors in "Add account" and "Sync all" (#1264).** A declared connector is a
  source of "Add account", and each connection to one is a row of "Sync all".
- **The declared connectors in Settings (#1264).** An administrator sees each connector the
  instance declares, its state and what to do when it is not ready; the instance alert reports
  one that members use and that stopped answering.
