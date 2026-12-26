fn main(){ let v: Vec<u32> = (1..=5).collect(); println!("Ola do Linux, soma {}", v.iter().sum::<u32>()); for a in std::env::args(){ println!("arg {a}"); } }
