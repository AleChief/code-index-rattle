pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    pub fn below(&mut self, n: usize) -> usize { ((self.next() >> 33) as usize) % n }
    pub fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str { v[self.below(v.len())] }
    pub fn chance(&mut self, p: usize) -> bool { self.below(100) < p }
}
pub mod gen_re;
