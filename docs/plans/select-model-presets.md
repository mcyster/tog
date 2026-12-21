# Select a model preset

Let users choose an everyday model once, then switch models for a task
without losing the conversation. Give new users a free way to try tog and
help them decide whether another model is worth paying for.

Start with the CLI. Once users can manage their choices without a working
model, expose the same operations through tools. The steps below describe
planned work. The command examples are proposals.

## 1. Choose presets from the CLI

A **model preset** names a reusable configuration. It can select a driver,
provider, model and driver settings such as reasoning effort or processing
tier. Keep credentials, workspace, tools and permissions outside the preset.

Start with user-defined presets in a configuration file. A user who has
defined `everyday` and `review` could run these commands.

```sh
tog :model-preset list
tog :model-preset show review
tog :model-preset default everyday
tog --model-preset review "Review the changes on this branch"
```

Give each choice a clear lifetime.

- The user default supplies the initial choice for new sessions.
- `tog :model-preset use review` changes the current [session](continue-the-current-conversation.md).
  Another session can use a different model on the same conversation.
- `--model-preset review` applies to one turn. The next turn resumes the
  session's selection.

Keep selection and validation behind a shared configuration API. The CLI
should let users inspect the effective model and recover from a broken
selection without calling a model.

Follow the [driver description plan](describe-model-drivers.md). Apply driver
defaults, then the chosen preset, then explicit invocation settings. The
driver interprets its settings. Record the resolved configuration so editing
a preset cannot change the meaning of earlier requests.

## 2. Manage presets in conversation

Expose the same operations through tools. Let users inspect the current
model, list and read presets, create, edit or delete a preset, change the
user default and switch the current session.

For example, “Save my current settings as review and make everyday my
default” should leave this session on its current model. “Switch to
everyday” should take effect on the next turn, even if the current turn
needs more model calls. Verify both changes from the CLI.

## 3. Start new users on a free model

Use a built-in free preset when the user has made no choice. Preserve
existing preferences. Explain any account, credential, quota and data
sharing requirements before sending repository content.

Evaluate a fixed free model and a router such as `openrouter/free`. Check
that each can call tools, interpret results and help a user change presets
over several turns. If a router selects the model, preserve the model it
reports on each response alongside the requested route.

When free capacity runs out, explain how to wait or switch from the CLI.
Never fall back to a paid model automatically.

## 4. Help users choose a model

Give a model selection skill a small catalogue of capabilities, prices and
free-tier limits. Ask about the user's work and budget. Explain the trade-offs
and offer to keep the free preset or try another model for one turn. Use the
existing tools to save the user's choice with their approval.

A user should be able to say “The free model works for me” and finish setup.
They can ask for a new recommendation later.

## Later work and open choices

- Should editing a preset affect sessions that already selected it? What
  happens if the user deletes their current or default preset?
- How should tog identify existing users who relied on the previous default
  without saving a preference?
- Later, use [recorded usage](record-model-usage.md) to compare actual costs
  with estimates for other models. Treat missing costs as unknown. Consider
  spending limits separately.
