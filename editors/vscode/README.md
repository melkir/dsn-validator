# DSN for VS Code and Cursor

Checks `.dsn` files while you type, offline, with the `dsn` command:

- errors and warnings where they occur;
- the name, format, values and rules of a field when you hover over it;
- the allowed values and their meaning when you type a value;
- corrections to choose from with the light bulb.

Checks are partial: only DSN-Val is authoritative.

Install the `dsn` command first. If the editor does not find it, put its
full path in the setting `dsn.path`.

`.dsn` files open in ISO-8859-1, their official encoding.

To apply the automatic corrections each time you save, add this to your
settings. Check first that no line is missing, because a wrong total can be a sign
of it:

```json
"[dsn]": { "editor.codeActionsOnSave": { "source.fixAll": "explicit" } }
```
