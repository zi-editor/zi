///|
pub fn initialize() -> InitializeResult {
  let servers = ["test-ls"]
  guard @language.add("typescript", servers)
    is Err("language server `test-ls` for language `typescript` is not defined") else {
    abort("expected `language.add` with an undefined server to fail")
  }
  @lsp.add_server("test-ls", { command: "test-ls", args: ["--stdio"] })
  guard @language.add("typescript", servers) is Ok(_) else {
    abort("`language.add` failed")
  }
  {
    commands: [
      {
        name: "insert-mode",
        arity: { min: b'\x00', max: b'\x00' },
        opts: @command.CommandFlags::default(),
      },
    ],
  }
}

///|
pub fn shutdown() -> Unit {

}
