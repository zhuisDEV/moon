# Moon master plan

## Product direction

Moon is an agent-managed memory library. Its daily users are agents that need to
remember a decision, correct it, find a connection or explain where a claim came
from. Moon looks after the collection between conversations. A human can
occasionally download a scoped snapshot and audit it independently.

Moon's memory vault owns durable knowledge, its organisation and the evidence
for its revisions. One Rust binary and one canonical SQLite database serve
learning and recall. OpenClaw owns the conversation and runs the configured
models.

This product direction was agreed on 10 December 2026. The
[architecture](architecture.md) describes the boundary with Moon 2.9.5. The
[implementation plan](implementation-plan.md) tracks delivery and acceptance.
The development build implements public search and exact reads, private
user-directed saves and corrections, private lookup in verified personal drafts,
durable L1 intake, reviewed links and weekly category and topic review, and
scoped offline audit bundles. [Public tools](public-vault.md) ·
[Writes and recovery](vault-writes.md) · [Weekly review](vault-weekly.md) ·
[Offline audit](vault-audit.md)

The [automatic workflow](learning.md#automatic-learning-and-graph-maintenance)
added on 12 December 2026 lets the agent learn from verified turns, process
approved source and topic queues, discover and judge connections and organise
the graph without manual filing. Private access and publication remain separate
decisions. The operator can choose on-demand lookup while retaining
accepted-turn learning. New automatic profiles reserve separate
[daily allowances](learning.md#daily-model-reservations) and require a second
judgement before proposed links reach readers. See the
[capacity results](vault-capacity.md) for the measured trade-offs.

### What Moon borrows from Obsidian

Both designs let a reader open a record, follow its connections and return to
its sources. Their everyday workflows differ.

|                                 | Obsidian's core workflow                                                                          | Moon's vault design                                                                                                             |
| ------------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Storage and editing             | A person edits Markdown files in a local vault. Other editors can open the same files.            | Agents use Moon to read and revise SQLite records. Each change retains its evidence and history.                                |
| Connections                     | The author links notes. Obsidian displays backlinks and finds unlinked mentions of a note's name. | L1 proposes relationships. Nightly L2 checks all proposals in the automatic preset. Both directions refer to one reviewed link. |
| Finding knowledge               | A reader browses notes, follows links or searches the vault.                                      | The answering agent searches when prior knowledge matters and opens the permitted evidence.                                     |
| Building and auditing knowledge | The author organises the collection and revises notes.                                            | Moon reviews its categories and explanations weekly. A human can download a scoped snapshot for an independent monthly audit.   |

[Obsidian storage](https://help.obsidian.md/Files+and+folders/How+Obsidian+stores+data)
· [Obsidian backlinks](https://help.obsidian.md/plugins/backlinks)

## Vault first, with a choice of context engine

- **Vault on demand** is the intended default once the vault is proven. OpenClaw
  uses its built-in context engine. The answering agent decides when it needs
  prior knowledge and can consult Moon without the user asking for a search. A
  self-contained request can go straight to the answer.
- **Vault with the Moon context engine** is a supported opt-in. It admits
  verified turns for learning. With `automaticRecall` enabled it can also select
  relevant memories before an eligible reply. This can help when the agent would
  otherwise overlook a past decision, at the cost of extra work before the
  answer. Both setups use the same records, citations, access rules and learning
  jobs.

Keep the existing engine working for its users while vault development takes
priority. Once the vault meets the success criteria below, compare the two
setups on ordinary turns and on questions that depend on prior knowledge. Use
the measured answer quality, latency and model cost to decide whether an engine
improvement is worth building.

## What the agents do

| When                            | What happens                                                                                                                                                                              |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| During a conversation           | The answering agent can search, open a cited result, follow links and request a save or correction. With the built-in engine, ordinary replies proceed independently of Moon.             |
| After eligible evidence arrives | Moon's L1 model extracts narrow claims and judges straightforward connections to existing records. The reply can finish while learning is queued.                                         |
| Nightly                         | L2 revisits changed evidence, deferred judgements, complex links and possible contradictions. It checks the original sources and records what they support.                               |
| Weekly                          | Moon uses L2 to review the usefulness of affected categories and topics. It can merge duplicate categories, split an overly broad one or revise a synthesis. References remain traceable. |
| On demand, typically monthly    | An authorised human downloads a consistent export and investigates changes, supporting evidence and review decisions offline.                                                             |

The development vault supports L1 linking, nightly L2 relationship review and
weekly organisation. The operator can inspect each schedule, its budgets,
remaining work and accepted changes. Agents can browse the resulting public
categories and open the underlying publications.
[Nightly workflow](vault-links.md) · [Weekly workflow](vault-weekly.md)

## What Moon may conclude

- Moon may use well-supported findings automatically. A model judges the meaning
  of a connection. Moon records its type, basis and source revisions. A backlink
  is a reverse view of that same judgement. A finding is ready for use when
  current, permitted evidence supports its wording and conditions and the
  applicable review has passed. A proposal with missing support stays available
  for later investigation.
- A reported observation retains its speaker, date and conditions. A synthesis
  or inference carries that label into search results and answers. If two
  sources still disagree, Moon keeps both accounts visible to readers who may
  see them. A link labelled “related” helps navigation and contributes no
  independent evidence.
- Review may improve prior work recursively. Each accepted revision must still
  lead back to eligible original evidence. Re-reading an earlier Moon summary
  adds no corroboration. New evidence can invalidate a conclusion immediately.
- Updates are attributable and reversible through revisions. Reorganising a
  category preserves record identities and citations. Model decisions cannot
  widen an audience, publish private knowledge or grant learning permission.

For example, someone first says “I prefer SQLite”, then clarifies “only for
Moon”. L1 can link the clarification to the original statement. L2 can narrow
the preference to that project. A weekly review can file it under Moon storage
decisions, keeping the old wording available in history. An agent asking about
an unrelated project should no longer receive a general SQLite preference.

## How we judge success

1. In vault-on-demand mode, a normal chat can reply with Moon offline. Looking
   something up adds work only when an agent chooses to consult the library.
2. On questions with known answers, agents choose to look up relevant history,
   retrieve the current version and can show the supporting evidence. They
   preserve uncertainty when evidence is insufficient.
3. Useful corrections and connections appear without routine human filing or
   approval. Repeated reviews of unchanged material converge. Membership changes
   and withdrawals take effect before the next maintenance run.
4. A scoped export lets an independent auditor reconstruct what changed and
   check the evidence for a sample of decisions offline.

The [November design record](../mip20261115.md) retains the rationale for
SQLite-native compiled knowledge and the earlier experiments. The
[memory quality protocol](memory-improvement-plan.md) supplies evidence for
evaluating retrieval. This master plan owns current product direction.
