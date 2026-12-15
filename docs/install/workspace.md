### Working in this project

For a project task, make your first command from the project root
`./.benedict/library work open "the user's task" "my first hypothesis or the condition I need to check"`.
This records the starting judgment in the project's reading room. Keep the returned work ID.
When the same task was worked on before, `earlier_work` lists those attempts with the
corrections, sources and observations noted on them; read them before deciding, and mark what
they left unconfirmed as still unconfirmed. For other earlier work, find its title in
`recent_work` (`./.benedict/library work list` shows the latest ten) and run
`./.benedict/library work show ID`. For older tasks use
`./.benedict/library recall --query work/open` to find the ID.
Use `./.benedict/library search "terms"` and `./.benedict/library read "path"` for sources.
As evidence changes your judgment, append it to the same work ID with
`./.benedict/library work note ID "decision and reason" "source path or earlier work ID"`.
Before you build, list each rule, number, default or approval step you are about to put in, one per condition, with
the words that say it: `./.benedict/library work condition ID "condition" --quote "words of the task"`, or
`--quote "words" --source "path you read"`. Words that only name the subject do not say the rule: "a discount" does not
say when it applies or how it is rounded. When no words say it, use `--ask "question"`, or leave it out with
`--drop "reason"`. While `work show ID` counts conditions as `open`, build only the parts that do not depend on them,
put the questions in your reply and wait for the answers.
Before replying, save the exact nonsecret choices, the reason and any unresolved question. Read back the entry with `./.benedict/library work show ID` and check that someone can recover the choices without seeing your reply. Keep credentials out of the record.
Another session must be able to continue from `work show ID` alone.
