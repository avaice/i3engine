use jsparse::{Options, parse, strip_module_types, strip_types};

fn strip(src: &str) -> String {
    let out = strip_types(src).unwrap_or_else(|e| panic!("{src:?}: {} @ {}", e.message, e.span.start));
    assert_eq!(out.len(), src.len());
    parse(&out, Options::default()).unwrap_or_else(|e| panic!("{out:?}: {}", e.message));
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn annotations() {
    assert_eq!(strip("let a: number = 1, b: string[] | null;"), "let a = 1, b ;");
    assert_eq!(strip("const m: Map<string, Array<number>> = new Map<string, Array<number>>();"), "const m = new Map ();");
    assert_eq!(strip("function f<T extends object>(a: T, b?: number, ...rest: string[]): { x: T } { return { x: a }; }"), "function f (a , b , ...rest ) { return { x: a }; }");
    assert_eq!(strip("try {} catch (e: unknown) {}"), "try {} catch (e ) {}");
    assert_eq!(strip("let x!: number;"), "let x ;");
}

#[test]
fn arrows() {
    assert_eq!(strip("const f = (a: number, { b }: P = d, c?: string): void => a;"), "const f = (a , { b } = d, c ) => a;");
    assert_eq!(strip("const g = async (a: number): Promise<void> => {};"), "const g = async (a ) => {};");
    assert_eq!(strip("xs.map((x: Item) => x.id);"), "xs.map((x ) => x.id);");
    assert_eq!(strip("const h: (a: number) => void = a => {};"), "const h = a => {};");
    assert_eq!(strip("let v = c ? (a) : b;"), "let v = c ? (a) : b;");
    assert_eq!(strip("let v = c ? a : (b);"), "let v = c ? a : (b);");
}

#[test]
fn expressions() {
    assert_eq!(strip("const el = document.querySelector('#a') as HTMLInputElement | null;"), "const el = document.querySelector('#a') ;");
    assert_eq!(strip("el!.value = (x as any).y!;"), "el .value = (x ).y ;");
    assert_eq!(strip("const a = [1, 2] as const, b = { k: 1 } satisfies T;"), "const a = [1, 2] , b = { k: 1 } ;");
    assert_eq!(strip("const s = useState<number>(0);"), "const s = useState (0);");
    assert_eq!(strip("if (a < b && c > (d)) x = a < b;"), "if (a < b && c > (d)) x = a < b;");
    assert_eq!(strip("for (let i = 0; i < n; i++) f(i);"), "for (let i = 0; i < n; i++) f(i);");
    assert_eq!(strip("a != b; !a;"), "a != b; !a;");
}

#[test]
fn declarations() {
    assert_eq!(strip("interface A<T> extends B, C<T> { a: T; f(x: number): void }\nlet x = 1;"), "let x = 1;");
    assert_eq!(strip("type U =\n  | 'a'\n  | 'b';\ntype F<T> = T extends string ? A : B\nlet type = 1; type = 2;"), "let type = 1; type = 2;");
    assert_eq!(strip("declare const kingy: { exit(): void };\ndeclare function f(a: number): void;\nf(1);"), "f(1);");
}

#[test]
fn classes() {
    assert_eq!(
        strip("abstract class A<T> extends B<T> implements I, J { private readonly a: number = 1; static b?: string; public get c(): T { return this.a as T; } m<U>(x: U): U { return x; } }"),
        "class A extends B { a = 1; static b ; get c() { return this.a ; } m (x ) { return x; } }"
    );
}

#[test]
fn unsupported() {
    assert!(strip_types("enum E { A }").is_err());
    assert!(strip_types("class A { constructor(private x: number) {} }").is_err());
}

fn strip_module(src: &str) -> String {
    let out = strip_module_types(src).unwrap_or_else(|e| panic!("{src:?}: {} @ {}", e.message, e.span.start));
    assert_eq!(out.len(), src.len());
    parse(&out, Options { module: true, ..Options::default() }).unwrap_or_else(|e| panic!("{out:?}: {}", e.message));
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn modules() {
    assert_eq!(strip_module("import type { A } from './a';\nimport type B from './b';\nimport type * as C from './c';\nlet x = 1;"), "let x = 1;");
    assert_eq!(strip_module("import { type A, b, type C as D } from './a';"), "import { b, } from './a';");
    assert_eq!(strip_module("import type from './t'; import { type as t2 } from './u';"), "import type from './t'; import { type as t2 } from './u';");
    assert_eq!(strip_module("export type { A } from './a';\nexport type * from './b';\nexport { type T, v };\nconst v = 1;"), "export { v }; const v = 1;");
    assert_eq!(strip_module("export interface I { a: number }\nexport type T = string;\nexport declare const k: number;\nexport function f(a: T): I { return a as any; }"), "export function f(a ) { return a ; }");
    assert_eq!(strip_module("export abstract class A { m(): void {} }"), "export class A { m() {} }");
}
