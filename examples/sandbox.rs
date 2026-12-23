use offscript::sandbox::Runtime;
use serde_json::json;

fn main() -> anyhow::Result<()> {
    offscript::with_guest_stack(|| {
        let runtime = Runtime::new()?;
        let program = runtime.compile_typescript(
            r#"
            let count = 0;
            function transform(row: {title: string}) {
                return {title: row.title.trim(), index: ++count};
            }
        "#,
        )?;
        let mut first = program.sandbox().build()?;
        let mut second = program.sandbox().build()?;
        for sandbox in [&mut first, &mut second] {
            for title in [" Earth  ", "  Mars"] {
                println!("{}", sandbox.call("transform", &json!({"title": title}))?);
            }
        }
        Ok(())
    })
}
