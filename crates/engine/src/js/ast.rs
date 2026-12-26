//! Der Syntaxbaum von JavaScript.

use std::rc::Rc;

pub type Name = Rc<str>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bin {
    Add, Sub, Mul, Div, Mod, Pow, Shl, Shr, Ushr, And, Or, Xor,
    Eq, Ne, Same, NotSame, Lt, Gt, Le, Ge, In, Instance,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Logic { And, Or, Nullish }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Un { Not, Neg, Plus, BitNot, Typeof, Void }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set { Plain, Bin(Bin), Logic(Logic) }

#[derive(Debug)]
pub enum Key { Name(Name), Private(Name), Computed(Expr) }

#[derive(Debug)]
pub enum Prop { Value(Key, Expr), Get(Key, Rc<Func>), Set(Key, Rc<Func>), Spread(Expr) }

#[derive(Debug)]
pub enum Expr {
    Num(f64),
    Str(Name),
    Template(Vec<Name>, Vec<Expr>),
    Tagged(Box<Expr>, Vec<(Name, Name)>, Vec<Expr>),
    Regex(Name, Name),
    Ident(Name),
    This, Super, NewTarget, ImportMeta, Null, Bool(bool),
    Array(Vec<Option<Expr>>),
    Object(Vec<Prop>),
    Func(Rc<Func>),
    Class(Box<Class>),
    Unary(Un, Box<Expr>),
    Delete(Box<Expr>),
    /// Schrittweite, davor oder dahinter, Ziel
    Update(f64, bool, Box<Expr>),
    Binary(Bin, Box<Expr>, Box<Expr>),
    Logic(Logic, Box<Expr>, Box<Expr>),
    Assign(Set, Box<Pat>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>, bool),
    New(Box<Expr>, Vec<Expr>),
    Member(Box<Expr>, Name, bool),
    Index(Box<Expr>, Box<Expr>, bool),
    Private(Box<Expr>, Name, bool),
    /// Umschließt eine Kette mit `?.`; bricht sie ab, ist alles `undefined`.
    Chain(Box<Expr>),
    PrivateIn(Name, Box<Expr>),
    Seq(Vec<Expr>),
    Spread(Box<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
    Import(Box<Expr>),
    /// In runden Klammern; so ein Ausdruck ist kein Muster.
    Paren(Box<Expr>),
}

#[derive(Debug)]
pub struct Elem { pub pat: Pat, pub default: Option<Expr> }

#[derive(Debug)]
pub enum Pat {
    Ident(Name),
    Array(Vec<Option<Elem>>, Option<Box<Pat>>),
    Object(Vec<(Key, Elem)>, Option<Box<Pat>>),
    Expr(Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role { Plain, Arrow, Method, Ctor, Derived, Init }

#[derive(Debug)]
pub struct Func {
    pub name: Name,
    pub params: Vec<Elem>,
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    pub role: Role,
    pub is_async: bool,
    pub is_gen: bool,
    pub strict: bool,
    /// Lage im Quelltext, für `toString`
    pub source: (usize, usize),
}

#[derive(Debug)]
pub enum Member {
    Method(Key, Rc<Func>),
    Get(Key, Rc<Func>),
    Set(Key, Rc<Func>),
    /// Der Anfangswert steckt in einer eigenen Funktion, denn er hat sein eigenes `this`.
    Field(Key, Option<Expr>),
    Block(Vec<Stmt>),
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Name>,
    pub parent: Option<Expr>,
    pub ctor: Option<Rc<Func>>,
    pub members: Vec<(bool, Member)>,
    pub source: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decl { Var, Let, Const }

#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Var(Decl, Vec<(Pat, Option<Expr>)>),
    Func(Rc<Func>),
    Class(Class),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    ForIn(Option<Decl>, Pat, Expr, Box<Stmt>),
    ForOf(Option<Decl>, Pat, Expr, Box<Stmt>, bool),
    While(Expr, Box<Stmt>),
    With(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Block(Vec<Stmt>),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr),
    Try(Vec<Stmt>, Option<(Option<Pat>, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Label(Name, Box<Stmt>),
    Empty,
    /// Quelle, (fremder Name oder `*`, eigener Name)
    Import(Name, Vec<(Name, Name)>),
    /// (eigener Name, Name nach außen)
    Export(Vec<(Name, Name)>),
    ExportFrom(Name, Vec<(Name, Name)>),
    ExportStar(Name),
}
