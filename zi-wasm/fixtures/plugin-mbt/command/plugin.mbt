///|
pub fn Handler::handler() -> Handler {
  Handler::new(0)
}

///|
pub fn Handler::dtor(_self : Handler) -> Unit {

}

///|
pub fn Handler::exec(
  _self : Handler,
  cmd : String,
  _args : Array[String],
  _force : Bool,
) -> Result[Unit, CommandError] {
  match cmd {
    "insert-mode" => {
      @editor.set_mode(Insert)
      guard @editor.get_mode() is Insert else { abort("expected insert mode") }
      Ok(())
    }
    _ => Err(Message("unexpected command: `\{cmd}`"))
  }
}
