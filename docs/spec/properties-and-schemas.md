# Properties and schemas

How the `PRP` rules of [the rulebook](../implementation-roadmap.md#prp-properties-and-schemas) behave. Schemas live in `.notes-app/schemas/`.

## Where properties come from

A property has a source: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` inside a sentence), or `catalog` (a value the app stores for a field declared `storage: app`). See `REQ-PRP-03`.

## Adding a property

The inspector's form adds any key, also on a note with no type. The person picks Text (the default), Number, Yes or no, Date, Link, or List, and the value is checked against that choice before anything is written. A link is written as `"[[name]]"`, and a list is split at commas. Fields that a type declares keep their own menu. See `REQ-PRP-01`.

## Which block owns a property

A paragraph made only of `key:: value` lines right after a heading, with no blank line or one blank line and nothing in between, belongs to the heading's scope. Two or more blank lines leave it with the parent scope. An inline span belongs to its containing block and creates no child scope. See `REQ-PRP-04`.

## Making a type

"Make a type from this note" writes `.notes-app/schemas/<id>.schema.json` with the note's own properties in order, each optional unless ticked as required. The type matches notes where a text property has a value, or notes in a folder. Under the rule the dialog says how many notes match it now, counting this one. It starts from the first text property whose value only this note has, then from the folder if this note is alone in it, and only then from the first text property. A type is changed afterwards in [the Schemas section](#the-schemas-section). The dialog writes with the vault generation it opened in, so the host refuses a save made after another folder opened; opening a folder also closes it. An error is read as the description of the field at fault, or of Save when no field is, and a choice that is unavailable says why. See `REQ-PRP-02`.

## The Schemas section

"Schemas" in [Settings](workbench-and-styling.md#settings), or the command "Show schemas", lists every `.json` file in `.notes-app/schemas/` with how many notes it describes now. A file with a problem has a mark, also one that is not JSON. Choosing one opens it, and "New schema" starts an empty one.

The form shows which notes the schema is for, its properties in the order a note shows them, what a new note from it starts with, and under "More" its title, the schemas it extends, and whether it describes notes or blocks. A rule with another test than "is", such as `in` or `all`, is shown as written. Everything else, such as `shapes` and `transitions`, is under "The file itself", which holds the whole text. The form and the text are one draft, so a change in either shows in the other, and members the form does not know stay. The form writes the file with two spaces of indent; line endings stay.

A save is refused when the text is not one JSON object, repeats a member, declares an ID that another file has, or changed on disk since it was read. A new file is named after its ID and never replaces one. Deleting moves the file to `.notes-app/schemas/.deleted/`, says which other declaration files still name it, and changes no note. See `REQ-PRP-24`.

## Inheritance

Scopes are the file, its headings, and their blocks. The only axis is `structural`, and responses name it in `axis` so that other axes can be added without changing the API (`REQ-PRP-19`).

A field's `x-notes.merge` says how values along the axis combine: `override` (default) takes the nearest value; `union` and `intersect` combine lists; `min` and `max` compare numbers, dates, or datetimes. `!unset` ends the walk. Write it as `"!unset"` in YAML, or `unset: true` in the catalog. `null` and empty values are ordinary empty values. Deleting an app value is `remove: true`, which lets inheritance resume. See `REQ-PRP-06` and `REQ-PRP-08`.

## Conflicts

| Situation | Under `override` | Under a combining mode |
| --- | --- | --- |
| Two values for a key in one scope | No effective value; ancestors are not used (`REQ-PRP-05`) | The scope adds nothing (`REQ-PRP-09`) |
| The two stores disagree about a value | Same as above | The scope adds nothing |
| A value of the wrong type for the mode | The value is what it is, and validation reports it | No value, status `invalid_type` (`REQ-PRP-07`). An empty value is not wrong: the scope adds nothing |
| `min` or `max` reaching both numbers and dates | Not combined | No value, status `type_conflict` (`REQ-PRP-10`) |

The legacy decision `D103` said a wrong-typed scope was ignored with an information diagnostic. `REQ-PRP-07` replaces that. How values are compared is `REQ-PRP-10`.

## Value types

Integers beyond 2^53 are kept in `properties.value_int` and cross to the UI as strings (`REQ-PRP-11`).

## Which schemas match

`x-notes.match` holds `property`, `tag`, `folder`, and `all` selectors, which can be combined. Precedence is in `REQ-PRP-12`: property selectors are sorted by key, value, and schema ID; tag selectors by normalized tag and schema ID; folder globs by most literal segments, then fewest wildcards, then schema ID. 

A schema declares what it describes with `x-notes.applies_to`: `note` (the default), `block`, or `both` (`REQ-PRP-16`). Any other value makes the schema invalid. A block matches by its own properties and the tags on its own lines, never by folder, so a `folder` selector does not match a block. The block schemas a block matches are composed, and their checks report on that block.

A field a block schema declares applies over the note's at that block, so its type, merge mode and default shape the value inherited there. A formula a block schema declares is computed at that block, and the property editor lists the block's fields over the note's there. A field only a block schema requires is not marked required in that list; its diagnostic still reports it.

## Schema keywords

The accepted keywords are `$schema`, `$id`, `title`, `description`, `type`, `enum`, `const`, `default`, `required`, `properties`, `items`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `minLength`, `maxLength`, `pattern`, `format` (`date`, `date-time`, `uri`, `email`), and `x-notes`. See `REQ-PRP-14`. Constraints report; they do not refuse (`REQ-PRP-15`).

## Task statuses

`.notes-app/tasks.json` sorts status characters into `open`, `complete`, and `excluded`. See `REQ-PRP-17` and `REQ-PRP-18`.

## Computed properties

A value can be computed in two ways, which share one tier:

- A schema field with a `formula` yields a value with source `formula`.
- A `[[derive]]` rule in `.notes-app/rules/*.toml` yields a value with source `rule:<id>`.

One order holds wherever a key is read: the inspector, views, queries, and `nearest()` on a linked note. A value you or the app wrote comes first, including an inherited one; then a computed value; then the schema's seed `default` (`REQ-PRP-20`). A formula is not evaluated for a note that already has a written value; the inspector marks it overridden and the response carries an information diagnostic naming the field. A rule and a formula that give one key different non-null values conflict, as two rules do (`REQ-PRP-22`). Rule errors are covered by `REQ-PRP-23`.
