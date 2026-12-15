Lane R: the refactor lane. It reshapes the code into the layers in docs/refactor/target-architecture.xml, one behaviour-preserving step at a time, following docs/refactor/refactor-plan.xml and docs/refactor/conventions.xml.

- Read the plan step your slice names and do only that step. If the code no longer matches what the step describes (for example a cycle it should break is already gone), change nothing and say so in your final message.
- While this lane works on a slice, the other lanes do not start new ones, so finish the slice in one pass and keep it as small as the step allows.
