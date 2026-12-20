# Editorial Model and Lifecycle

**Project:** The Blank Page\
**Document status:** Consolidated design decisions\
**Scope:** Editorial entities, revisions, performances, publication, and
deletion lifecycle

## 1. Purpose

This document defines the editorial model of The Blank Page. It
separates the enduring structure of an author's work from the writing
sessions through which that work is produced.

The application is intended to make an author's work and writing process
available to readers. It is not intended to solve the entire publishing
or production chain. Exporting an entire work to different formats is
planned, but is outside the initial implementation scope.

The rules marked as **Future** are deliberately excluded from the
initial implementation.

## 2. Core concepts

The model has four primary entities:

-   **Work:** an editorial container, such as a book, collection, novel,
    or essay.
-   **Text:** an individual textual unit belonging to exactly one work.
    Examples include a chapter, short story, poem, preface, or
    standalone piece.
-   **Revision:** a stable state of a text at a particular point in its
    editorial history.
-   **Performance:** a writing session focused on exactly one text, with
    its own lifecycle and, when recorded, a detailed event log.

These entities have distinct identities and lifecycles. A performance is
not a text, and a text is not a work.

## 3. Relationships and cardinalities

### 3.1 Work and Text

-   A work contains zero or more texts.
-   Every text belongs to exactly one work.
-   A work may be created before it contains any text.
-   A text cannot exist independently of a work.
-   If an author creates a text without selecting an existing work, the
    application creates a work for it automatically.
-   The automatically created work initially takes the relevant
    properties of the text, including its title.
-   Texts within a work have an author-defined order.
-   A text can be moved from one work to another. Its identity and
    history remain unchanged.
-   Moving a text may leave its former work empty. The author may then
    delete that empty work if desired.
-   A work contains a flat, ordered collection of texts. There is no
    hierarchy of nested parts, sections, or sub-works in the initial
    version.
-   A text belongs to one work only. It cannot be shared by multiple
    works.

### 3.2 Text and Revision

-   A text has one or more revisions once its initial content has been
    created.
-   A revision represents a stable state of the text, not necessarily a
    correction or improvement.
-   Revisions may be incomplete, complete, or simply different from
    earlier revisions.
-   The current revision is the latest editorial state selected as
    current by the application.
-   Earlier revisions remain distinct historical states.
-   The visibility of a revision is independent of whether it is the
    current revision.

### 3.3 Text and Performance

-   A performance concerns exactly one text in the initial version.
-   A text may be worked on through multiple performances.
-   A performance may be publicised or may take place without an
    audience.
-   A performance is optional. The author may write and edit outside a
    performance.
-   A performance has its own start, end, event history, replay, and
    performance statistics.
-   A performance does not become the text or the revision it produces.

**Future:** Allowing one performance to work on multiple texts is a
possible extension, not part of the initial version.

## 4. Creating and editing texts

### 4.1 Creating a text

When a text is created without an existing work being selected, the
application creates a work automatically. The new work initially
inherits relevant properties from the text, including its title.

The author may subsequently move the text to another work. If the
automatically created work becomes empty, the author may delete it.

### 4.2 Editing outside a performance

The author is free to edit a text without starting a performance.

An edit made outside a performance produces a new revision. It does not
produce a detailed performance event log.

The application must therefore support revisions that have no
corresponding performance.

### 4.3 Editing during a performance

A performance records the writing activity in its event log. At the end
of the performance, the resulting text state is preserved as a revision,
including when the text remains incomplete.

The revision is a stable editorial snapshot. The performance event log
is a separate record of how the author reached that state.

A performance that does not change the text does not need to create a
duplicate revision.

### 4.4 Revision restoration

Direct restoration of an earlier revision is not required in the initial
version. The author can obtain an equivalent text state by copying the
earlier revision's content into the current text, thereby creating a new
revision through ordinary editing.

**Future:** Provide a dedicated restore action. Restoring an old
revision must create a new current revision and must not erase later
revisions.

## 5. Performance lifecycle and privacy

A performance is an optional mode of writing that records the editing
process.

-   The author may write without a performance.
-   The author may start a performance without allowing spectators.
-   The author does not have to publicise a performance.
-   A performance without spectators still records its event history and
    can produce a revision.
-   A performance is associated with one text only in the initial
    version.
-   A text can have multiple performances over its lifetime.

Access-control features are outside the current scope and are planned
for a future version. The initial design must not assume that every
performance is public merely because the application supports public
performances.

## 6. Publication and visibility

Publication is hierarchical. A child object cannot be more visible than
its parent, but it may be more restricted.

Each object retains its own publication preference. The effective public
visibility is calculated from the preferences along the hierarchy.

### 6.1 Visibility rules

  Parent state      Child visibility
  ----------------- ----------------------------------------------------
  Work is private   All texts in the work are effectively private.
  Work is public    Each text may be public or private.
  Text is private   All revisions of the text are effectively private.
  Text is public    Each revision may be public or private.

A private parent overrides the public preference of any descendant for
the purpose of effective visibility. It does not erase or overwrite the
descendant's own preference.

### 6.2 Restoring a parent's public visibility

When a parent becomes private, descendants become effectively private
without losing their individual publication preferences.

If the parent later becomes public again, the descendants' previous
preferences take effect again.

For example:

1.  A work is public.
2.  Text A is public and Text B is private.
3.  The work is made private. Both texts become effectively private.
4.  The work is made public again. Text A becomes public again; Text B
    remains private.

The same rule applies between a text and its revisions.

### 6.3 New revision visibility

The author has a global setting that determines the default visibility
of newly created revisions:

-   **Inherit the text's visibility:** the new revision receives the
    text's publication preference.
-   **Private by default:** the new revision remains private until the
    author explicitly publishes it.

This setting is configured globally in the initial version. It affects
only newly created revisions and does not change existing revisions.

**Future:** Allow an individual work to override the global default for
revisions created within that work. No per-text override is planned.

### 6.4 Publication history

A revision's publication preference is independent of the current
revision.

If a public revision is followed by a new private revision:

-   the earlier revision remains public;
-   the new revision remains private;
-   the current revision may therefore be private while an earlier
    revision remains publicly available.

Making a newer revision current does not unpublish earlier revisions.

### 6.5 Incomplete works

An incomplete work may be published. Publication does not imply
completion or finalisation.

An incomplete work may contain incomplete texts, and its contents may
continue to evolve through later revisions and performances.

## 7. Deletion, trash, and restoration

The application provides a trash mechanism. Deletion from the trash is
permanent.

### 7.1 Deleting a work

-   A work may be moved to the trash even when it contains texts.
-   The application must warn the author that the work's contained texts
    and their associated revisions and performances will also be moved
    to the trash.
-   Restoring the work restores its contained editorial hierarchy,
    subject to the independent deletion state of descendants.
-   Emptying the trash permanently deletes the items it contains.

### 7.2 Deleting a text

Moving a text to the trash also moves its revisions and associated
performances to the trash.

Restoring the text restores its contained revisions and performances,
subject to their independent deletion state.

### 7.3 Deleting a revision or performance individually

A revision or performance may be moved to the trash independently,
without moving the text itself.

Deleting a performance does not delete the revision it produced.

Deleting a revision does not delete the performance associated with its
creation.

The lifecycle of a revision is therefore independent of the lifecycle of
the performance that produced it.

### 7.4 Restoration semantics

The trash must retain enough information about deletion context to
restore an item without accidentally restoring descendants that had
already been deleted independently.

The exact representation of deletion state and restoration relationships
is an implementation decision, but restoration must preserve the
author's prior deletion choices.

### 7.5 Permanent deletion

Emptying the trash permanently deletes the items in it. The
implementation must define and enforce the resulting treatment of
references from surviving records. It must not silently delete a
surviving revision merely because its originating performance was
permanently deleted, or vice versa.

## 8. Export

Exporting a work to different formats is part of the longer-term product
direction.

It is not required for the initial version and must not expand the
initial scope into a complete desktop-publishing or publishing-workflow
system.

## 9. Explicitly deferred features

The following are not part of the initial implementation:

-   Access-control management and granular audience permissions.
-   A single performance spanning multiple texts.
-   Direct restoration of an earlier revision.
-   Per-work defaults for the visibility of newly created revisions.
-   Exporting works to multiple output formats.

These items may be reconsidered later. Their presence in this section
does not imply a commitment to implement them.

## 10. Design principles

The implementation should preserve these principles:

1.  **The author controls the writing process.** A performance is
    optional; the author may write in any way they choose.
2.  **The work is not the text.** A work groups ordered texts; a text
    has its own revision history.
3.  **A performance is not a revision.** The performance records an
    event; the revision preserves an editorial state.
4.  **Incomplete work is first-class.** Neither a text nor a work needs
    to be complete to exist or be published.
5.  **History is not overwritten by later states.** New revisions do not
    erase earlier revisions or their publication state.
6.  **Visibility is inherited but preferences are preserved.**
    Restricting a parent must not destroy publication choices made for
    descendants.
7.  **Deletion is explicit and recoverable until the trash is emptied.**
    Parent deletion affects descendants, while revisions and
    performances may also be deleted independently.
8.  **Editorial identity survives relocation.** Moving a text to another
    work does not change the text, its revisions, or its performances.
