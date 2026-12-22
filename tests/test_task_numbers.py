"""The planner reads a short task number, never "#...", which is how it names
an element; the long ids stay what clients and other AIs use."""

from fallingfast.tasks import TaskStore


def test_the_summary_numbers_tasks_from_one_and_never_looks_like_an_element(tmp_path):
    ids = iter([2129181838000002, 2129181838000007, 2129181838000009])
    store = TaskStore(tmp_path / "t.sqlite", next_id=lambda: next(ids))
    first, second = store.add("first"), store.add("second")
    assert store.summary() == "task 1 [active] first\ntask 2 [queued] second"
    store.done(first.id)
    store.add("third")
    assert store.summary() == "task 2 [queued] second\ntask 3 [active] third"  # a number is never reused
    assert store.id_of(2) == second.id and store.id_of(second.id) == second.id
    assert store.id_of(4) == 4 and store.id_of(0) == 0  # no such task, as before


def test_the_planner_activates_and_finishes_a_task_by_that_number():
    from fallingfast.brain.loop import Brain
    from fallingfast.commands import parse_line

    ids = iter([2129181838000002, 2129181838000007])
    brain = Brain.__new__(Brain)
    brain.tasks, brain.note_task_id, brain.feedback = TaskStore(next_id=lambda: next(ids)), None, []
    for line in ('task add "one"', 'task add "two"', "task activate 2", "task done 1", "task done 9"):
        brain._task_cmd(parse_line(line))
    assert brain.feedback == [
        "task 1 added (active)",
        "task 2 added (queued)",
        "task 2 activated",
        "task 1 done",
        "task 9 not found",
    ]
    assert [t.status for t in brain.tasks.list()] == ["done", "active"]
