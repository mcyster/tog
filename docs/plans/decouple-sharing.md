# Keep sharing independent of the resources people and agents share

Humans, agents, and teams should be able to share resources with one another
or with the public. Resources start private. Public sharing requires an
explicit choice.

This is the agreed direction for future work. Defer implementation until a
concrete use case requires sharing. The asset store cleanup can proceed
independently.

## What a share means

A share records who grants an audience permission to do something with a
resource. A human, an agent, or a team can grant or receive access. The
public is also a possible audience.

Keep that relationship separate from the resource. A team can grant an
agent permission to read an immutable asset and later withdraw that grant.
The asset, its ID, and every conversation that references it stay unchanged.

Resource IDs appear in conversation history, logs, and model requests.
Knowing an ID grants no access. Permission to read a resource alone gives
the reader no permission to share it further.

## Who decides whether an operation can proceed?

Sharing expresses a grant. Authorization decides whether the participant may
perform the requested operation now. The surface handling the request must
enforce that decision. Other policies can still restrict access. For example,
a recipient may have to wait for a content scan before reading a shared file.

Keep audience membership and access rules out of resource stores. The
[tool discovery plan](discover-tools.md) describes the same distinction
between discovering a tool and obtaining permission to call it.

## First case to work through

A human shares a conversation with a team. One message mentions an asset ID.
Another has an attachment. The mention grants no access. The
[conversation asset plan](access-conversation-assets.md) defines how an event
identifies its attachments. Whether the team may open them remains a separate
decision.

Before implementing that case, answer three questions.

- Which attachments, including future ones, does the share cover?
- How do changes in team membership affect access?
- If the human revokes the conversation share, which independent grants
  still let a team member read an attachment?

Use those answers to test what each participant can read before and after
revocation. Leave the API and storage design open until then.
