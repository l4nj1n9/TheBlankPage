# The Blank Page
## Application specification package

**Version:** 1.0  
**Status:** Product decisions consolidated; implementation details remain where explicitly identified.

This package is intended to give an AI coding agent or a human development team a coherent, implementation-oriented description of *The Blank Page*. Read the documents in the following order:

1. `SPECIFICATION.md` — product scope and normative requirements.
2. `USER_FLOWS.md` — public and author journeys, screen behaviour, and state transitions.
3. `AUTHORING_AND_REPLAY.md` — editor, Markdown subset, event semantics, live/replay fidelity.
4. `ARCHITECTURE.md` — system boundaries, technology choices, persistence, transport, and security.
5. `DATA_MODEL.md` — proposed entities, lifecycle states, and event envelope.
6. `IMPLEMENTATION_PLAN.md` — delivery sequence, acceptance criteria, and development-agent rules.

### Normative language

The words **MUST**, **MUST NOT**, **SHOULD**, **SHOULD NOT**, and **MAY** express requirement strength.

### Important distinction

Product behaviour and architecture decisions already agreed are requirements. Concrete implementation details introduced to make the specification actionable are proposals unless marked as mandatory. Where a detail still requires a technical spike or validation, it is called out explicitly. The implementation agent must not silently turn an unverified assumption into a product decision.

### Product principle

> The application accompanies the performance; it does not direct it.

The author performs. The application records and presents the act of writing. Spectators observe without interacting with the author.
