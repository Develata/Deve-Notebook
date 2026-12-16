#[derive(Default)]
pub struct Heights(Vec<f32>);
impl Heights {
    pub fn new(h: impl Iterator<Item = f32>) -> Self {
        let mut v = vec![0.];
        v.extend(h);
        for i in 1..v.len() {
            let j = i + (i & i.wrapping_neg());
            if j < v.len() {
                v[j] += v[i]
            }
        }
        Self(v)
    }
    pub fn prefix(&self, mut i: usize) -> f32 {
        let mut s = 0.;
        while i > 0 {
            s += self.0[i];
            i &= i - 1;
        }
        s
    }
    pub fn update(&mut self, i: usize, delta: f32) {
        let mut j = i + 1;
        while j < self.0.len() {
            self.0[j] += delta;
            j += j & j.wrapping_neg()
        }
    }
    pub fn locate(&self, mut y: f32) -> usize {
        let mut i = 0;
        let mut bit = self.0.len().next_power_of_two();
        while bit > 0 {
            let j = i + bit;
            if j < self.0.len() && self.0[j] <= y {
                y -= self.0[j];
                i = j
            }
            bit >>= 1
        }
        i.min(self.0.len().saturating_sub(2))
    }
}
