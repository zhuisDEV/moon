# Offline vault audit

An operator can export one exact scope from the development vault and hand the
resulting file to an authorised reviewer. The reviewer can read it with a
browser or process the JSON on a disconnected computer. Export opens the vault
read-only; verification needs only the archive. Neither operation runs a model.

## Create a bundle

Use the development binary with a matching schema-28 vault. The example selects
`public`. For a private correction, use the speaker scope recorded on the
revision. For source learning, use the exact scope selected at import. Each
export takes one scope, and an empty result has the same shape as any other
bundle.

```sh
vault_home=/path/to/rehearsal-vault
audit_dir="$(mktemp -d)"
scope=public
moon --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json vault audit-export \
  --scope "$scope" --output "$audit_dir/moon-audit.tar.gz"
```

The receipt contains the archive path, scope, snapshot time, record count and
SHA-256 of the complete file. Export stages its files privately and publishes
the finished archive with owner-only permissions. Use a new destination for each
export. To find the scope of an explicit save, pass its stable reference to
`vault history` and read the `scope` field on the relevant revision.

```sh
moon --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json vault history --reference "$record_reference"
```

Copy the file through the recipient's authorised transfer channel and keep the
receipt digest separately. An archive is an independent copy of the evidence
visible at export time.

## Inspect offline

On the reviewing machine, verify the received archive against its expected scope
and the digest from the transfer receipt. Extract it into a new private
directory and open `index.html` in a browser.

```sh
moon --json vault audit-verify --bundle moon-audit.tar.gz \
  --scope "$scope" --sha256 "$receipt_sha256"
audit_view="$(mktemp -d)"
tar -xzf moon-audit.tar.gz -C "$audit_view"
```

The reader is a static local file. Use Find to locate a topic, quotation,
revision reference or category name. Click a reference to reach its target, or
follow **Referenced by** to see which decisions used that original. Record IDs
join the three JSON Lines files for offline analysis.

For a learned personal memory opened in a private chat, find the returned
revision or evidence token in the `private_reference` field of the scoped memory
or citation record. The citation links to its admitted original.

| File              | What to inspect                                                                                                                                |
| ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `manifest.json`   | Format version, database schema, exact scope, snapshot time, omission policy, record counts, file sizes and SHA-256 digests.                   |
| `memories.jsonl`  | Publication wording or permitted private revisions, write and learning receipts, and byte-located message evidence.                            |
| `knowledge.jsonl` | Accepted source claims, attributed originals, exact spans and eligible topic revisions with their interpreted, disputed and quoted statements. |
| `changes.jsonl`   | Reviewed relationships, their dispositions and cited originals; category revisions, successors, reasons and eligible reviewer receipts.        |
| `index.html`      | Linked view of the records above.                                                                                                              |

**Trace a correction.** Find a `write_receipt` with operation `correct`. Follow
its revision and citation. The earlier revision's `superseded_by` link points to
the corrected wording. The two citations lead to the separately admitted
messages. Citation byte offsets are zero-based, with an exclusive end, in the
UTF-8 text of the referenced original.

**Trace a disagreement.** Open a `relationship`, check its `basis` and
`disposition`, and follow each citation to its attributed original. An inferred
contradiction with disposition `unresolved` leaves both accounts visible. For a
category split, start at the original category revision and follow its
successors. The weekly receipt lists the effects accepted together. A topic
revision distinguishes the original statements from Moon's interpretation and
can point back to its eligible predecessor.

The verifier checks the archive layout, payload sizes and digests, per-kind
counts, exact row scopes, unique IDs and every declared reference. Pinning the
complete file digest checks that the recipient has the same bytes the operator
exported. Agreement about the meaning of the originals is a human judgement.

## What can be included

SQLite pins one read snapshot for all three projections. Each projection also
checks eligibility while it reads; an item expiring during a long export can be
omitted. A private correction must retain its audience, attribution and all
supporting citations. Public exports disclose only published wording and derived
material whose required originals are public. A withdrawn or purged source can
remove its topic, category label or dependent review even if other members
remain visible. Generated text cannot become an independent original.

A historical legacy assignment grants the saved wording only. For an
individually recovered record, the export can include the operator-verified
quote. A source import enters the audit trail when it supports an eligible claim
or topic. The manifest counts only included records. Source documents belong to
their exact source scope, and host audience scopes retain their own access
rules.

Schema 25 binds new weekly approvals to their exact affected revisions. An
eligible pre-upgrade revision retains its reason, members and original evidence.
A missing weekly receipt means that the exact association is unavailable in the
bundle. Model route, effort or authorship should be attributed only where the
retained records establish them.

[Vault qualification and reproduction](vault-qualification.md)
