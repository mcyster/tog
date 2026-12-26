# Give each participant a session

A session keeps track of a participant’s current conversation and environment.
The [terminal continuity plan](continue-the-current-conversation.md) covers how
tog remembers the current conversation across CLI invocations.

A developer and a reviewer can join the same conversation through separate
sessions. The developer can run tests while the reviewer has only read access.
If the reviewer switches conversations, the developer stays in the original one.

## Next steps

1. Keep the current conversation in the participant’s session. Starting a new
   conversation leaves the previous one available to resume.
2. Associate an environment with the session. For now, the environment determines
   which tools the participant can use.
3. Allow the participant to change environments and continue the same conversation,
   even if the previous environment has expired.

Later, the environment can also describe the team available to the participant.
Defer deciding how to group related conversations until we have a use for that
grouping.
