///|
pub fn initialize() -> InitializeResult {
  {
    commands: [
      {
        name: "hello",
        arity: { min: b'\x00', max: b'\x00' },
        opts: @command.CommandFlags::default(),
      },
    ],
  }
}

///|
pub fn shutdown() -> Unit {

}
