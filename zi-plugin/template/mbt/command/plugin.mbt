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
    "hello" => {
      @editor.set_mode(Insert)
      Ok(())
    }
    _ => Err(Message("unknown command: `\{cmd}`"))
  }
}
