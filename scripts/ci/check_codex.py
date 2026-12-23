"""A real, signed out Codex CLI: found, trusted, and still able to be locked down."""

from fallingfast.providers import chatgpt

codex = chatgpt.find_codex()
assert codex, "the Codex CLI was not found, or not trusted"
print("found", codex)
status = chatgpt.login_status(codex)
assert status == "signed-out", status
argv = chatgpt.launch_argv(codex)  # raises when this Codex cannot be locked down
print("locked down:", " ".join(argv[1:]))
