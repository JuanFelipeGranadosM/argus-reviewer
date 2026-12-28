//! argus-reviewer: motor determinista de auditoría estática y refactorización de código Python y
//! JavaScript/TypeScript generado por agentes.

pub mod arena;
pub mod binder;
pub mod clones;
pub mod config;
pub mod console;
pub mod context;
pub mod cst;
pub mod gate;
pub mod git;
pub mod hooks;
pub mod lexer;
pub mod modules;
pub mod parser;
pub mod progress;
pub mod reporters;
pub mod rules;
pub mod scan;
pub mod similar;
pub mod structure;
pub mod syntax;
pub mod watch;
