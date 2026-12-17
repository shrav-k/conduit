# Expected failures

Use one fragment per order for the cases that the build still fails. The runner
checks all fragments as [one list](../README.md#expected-failures) (DEC-190).
Keep this README even when there are no entries.

Name the fragment for its order in lowercase or, when there is no order, for its
branch with slashes replaced by hyphens. Start with a lowercase letter or digit,
then use lowercase letters, digits, `.` and `-`, followed by `.yaml`. The name is neither `index.yaml`
nor `case.yaml`. Put the regular file directly under this directory. It holds JSON with a
nonempty `cases` list, written with `serde_json`'s pretty printer and a final newline.

For example, `415-expected-failures-as-fragments.yaml` could hold this one-entry fragment:

```json
{
  "cases": [
    {
      "id": "sectioned-consumes-asking",
      "reason": "SCT-008: the first build does not offer request-access.v1; DEC-064's controller orders make it pass"
    }
  ]
}
```
