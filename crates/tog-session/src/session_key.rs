pub trait SessionKey {
    fn namespace(&self) -> &str;

    fn value(&self) -> &str;
}
