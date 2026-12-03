use derive_convert::Convert;

#[derive(Convert)]
#[from(V1 = "Color1")]
enum Color {
    Red,
    #[from(V1(rename("Blues")))]
    Blue,
    #[from(V1(skip))]
    Green,
}

#[allow(dead_code)]
enum Color1 {
    Red,
    Blues,
}

#[derive(Convert)]
#[from_self(COMMON = "Color")]
#[allow(dead_code)]
enum Color2 {
    Red,
    Blue,
    Green,
}

#[derive(Convert)]
#[from(V1("Foo1", ignore("_c")))]
#[from_self(V3("Foo3", default("e")))]
#[allow(dead_code)]
struct Foo {
    a: i32,
    b: String,
    #[from(V1(default))]
    d: f64,
}

struct Foo1 {
    a: i32,
    b: String,
    _c: (),
}

#[derive(Convert)]
#[from_self(COMMON = "Foo")]
struct Foo2 {
    a: i32,
    b: String,
    d: f64,
}

#[allow(dead_code)]
struct Foo3 {
    a: i32,
    b: String,
    d: f64,
    e: Vec<u8>,
}

#[allow(dead_code)]
#[derive(Convert)]
#[from(V1 = "FooColor1")]
enum FooColor {
    #[from(V1(rename("Bar")))]
    Foo(Foo),
    #[from(V1(rename("Colour")))]
    Color {
        color: Color,
    },
    Another(#[from(rename("color"))] Color),
}

#[allow(dead_code)]
enum FooColor1 {
    Bar(Foo1),
    Colour { color: Color1 },
    Another { color: Color1 },
}

#[allow(dead_code)]
#[derive(Convert)]
#[from_self(COMMON = "FooColor")]
enum FooColor2 {
    #[from_self(COMMON(rename("Foo")))]
    Bar(Foo2),
    #[from_self(COMMON(rename("Color")))]
    Colour { color: Color2 },
    Another {
        #[from_self(rename("0"))]
        color: Color2,
    },
}
