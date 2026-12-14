//! Host-only adapter. DAGPipe owns topology validation and ordering.
use proc_macro::TokenStream;
use quote::quote;
use syn::{Error, Expr, ExprCall, Lit, Result};

fn literal(expr: &Expr) -> Result<String> {
    if let Expr::Lit(syn::ExprLit {
        lit: Lit::Str(s), ..
    }) = expr
    {
        return Ok(s.value());
    }
    Err(Error::new_spanned(
        expr,
        "expected a literal chip or port name",
    ))
}

fn ordered(call: &mut ExprCall) -> Result<()> {
    if call.args.len() != 4 {
        return Err(Error::new_spanned(
            call,
            "expected graph ID, input, output, chips",
        ));
    }
    let id = literal(&call.args[0])?;
    let input = literal(&call.args[1])?;
    let output = literal(&call.args[2])?;
    let Expr::Array(array) = &mut call.args[3] else {
        return Err(Error::new_spanned(call, "expected a fixed chip array"));
    };
    let mut rows = Vec::new();
    for expr in &array.elems {
        let Expr::Call(chip) = expr else {
            return Err(Error::new_spanned(expr, "expected Chip::new"));
        };
        if chip.args.len() != 5 {
            return Err(Error::new_spanned(
                chip,
                "expected chip name, ports, effect and function",
            ));
        }
        rows.push((
            literal(&chip.args[0])?,
            literal(&chip.args[1])?,
            literal(&chip.args[2])?,
        ));
    }
    let ports: Vec<_> = rows
        .iter()
        .map(|(n, i, o)| (n.as_str(), i.as_str(), o.as_str()))
        .collect();
    let graph = pipeline_runtime::ontology::chain_graph(&id, &input, &output, &ports);
    let order = pipeline_runtime::graph_topology(&graph)
        .map_err(|e| Error::new_spanned(&array, format!("{id}: {e}")))?
        .order;
    array.elems = order
        .iter()
        .map(|name| array.elems[rows.iter().position(|r| &r.0 == name).unwrap()].clone())
        .collect();
    Ok(())
}

fn compile(expr: &mut Expr) -> Result<()> {
    let Expr::Call(call) = expr else {
        return Err(Error::new_spanned(expr, "expected StaticChain::bind_chips"));
    };
    if let Expr::Path(path) = call.func.as_ref() {
        if path.path.is_ident("Ok") && call.args.len() == 1 {
            return compile(&mut call.args[0]);
        }
        if path
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "bind_chips")
        {
            ordered(call)?;
            *expr = syn::parse_quote!(const { #call });
            return Ok(());
        }
    }
    Err(Error::new_spanned(expr, "expected StaticChain::bind_chips"))
}

#[proc_macro_attribute]
pub fn compile_chips(_: TokenStream, tokens: TokenStream) -> TokenStream {
    let mut function = syn::parse_macro_input!(tokens as syn::ItemFn);
    let Some(syn::Stmt::Expr(expr, None)) = function.block.stmts.last_mut() else {
        return Error::new_spanned(function, "expected a final chip binding")
            .into_compile_error()
            .into();
    };
    match compile(expr) {
        Ok(()) => quote!(#function).into(),
        Err(e) => e.into_compile_error().into(),
    }
}
