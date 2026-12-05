//! Réseau de neurones de RNNoise (`rnn.c`) : couches denses et GRU aux
//! poids sur 8 bits, activations approchées par table.

use super::model::{self, TANSIG_TABLE};

const WEIGHTS_SCALE: f32 = 1.0 / 256.0;
pub(crate) const MAX_NEURONS: usize = 128;
const INPUT_SIZE: usize = 42;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Tanh,
    Sigmoid,
    Relu,
}

pub struct Dense {
    pub bias: &'static [i8],
    pub input_weights: &'static [i8],
    pub nb_inputs: usize,
    pub nb_neurons: usize,
    pub activation: Activation,
}

pub struct Gru {
    pub bias: &'static [i8],
    pub input_weights: &'static [i8],
    pub recurrent_weights: &'static [i8],
    pub nb_inputs: usize,
    pub nb_neurons: usize,
    pub activation: Activation,
}

/// États des trois GRU (`RNNState`).
#[derive(Clone)]
pub struct RnnState {
    vad_gru_state: Vec<f32>,
    noise_gru_state: Vec<f32>,
    denoise_gru_state: Vec<f32>,
}

impl RnnState {
    pub fn new() -> Self {
        Self {
            vad_gru_state: vec![0.0; model::VAD_GRU.nb_neurons],
            noise_gru_state: vec![0.0; model::NOISE_GRU.nb_neurons],
            denoise_gru_state: vec![0.0; model::DENOISE_GRU.nb_neurons],
        }
    }
}

fn tansig_approx(mut x: f32) -> f32 {
    // Le C teste `!(x<8)` puis `!(x>-8)` pour attraper les NaN.
    if x.is_nan() || x >= 8.0 {
        return 1.0;
    }
    if x <= -8.0 {
        return -1.0;
    }
    if x.is_nan() {
        return 0.0;
    }
    let mut sign = 1.0f32;
    if x < 0.0 {
        x = -x;
        sign = -1.0;
    }
    // `(int)floor(.5f+25*x)` : la somme en float, floor en double.
    let i = ((0.5f32 + 25.0 * x) as f64).floor() as i32;
    x -= 0.04f32 * i as f32;
    let mut y = TANSIG_TABLE[i as usize];
    let dy = 1.0 - y * y;
    y += x * dy * (1.0 - y * x);
    sign * y
}

fn sigmoid_approx(x: f32) -> f32 {
    (0.5 + 0.5 * tansig_approx(0.5f32 * x) as f64) as f32
}

fn relu(x: f32) -> f32 {
    if x < 0.0 { 0.0 } else { x }
}

fn activate(a: Activation, x: f32) -> f32 {
    match a {
        Activation::Sigmoid => sigmoid_approx(x),
        Activation::Tanh => tansig_approx(x),
        Activation::Relu => relu(x),
    }
}

fn compute_dense(layer: &Dense, output: &mut [f32], input: &[f32]) {
    let m = layer.nb_inputs;
    let n = layer.nb_neurons;
    let stride = n;
    for i in 0..n {
        let mut sum = layer.bias[i] as f32;
        for j in 0..m {
            sum += layer.input_weights[j * stride + i] as f32 * input[j];
        }
        output[i] = WEIGHTS_SCALE * sum;
    }
    for o in &mut output[..n] {
        *o = activate(layer.activation, *o);
    }
}

fn compute_gru(gru: &Gru, state: &mut [f32], input: &[f32]) {
    let m = gru.nb_inputs;
    let n = gru.nb_neurons;
    let stride = 3 * n;
    let mut z = [0f32; MAX_NEURONS];
    let mut r = [0f32; MAX_NEURONS];
    let mut h = [0f32; MAX_NEURONS];
    // Porte de mise à jour.
    for i in 0..n {
        let mut sum = gru.bias[i] as f32;
        for j in 0..m {
            sum += gru.input_weights[j * stride + i] as f32 * input[j];
        }
        for j in 0..n {
            sum += gru.recurrent_weights[j * stride + i] as f32 * state[j];
        }
        z[i] = sigmoid_approx(WEIGHTS_SCALE * sum);
    }
    // Porte de remise à zéro.
    for i in 0..n {
        let mut sum = gru.bias[n + i] as f32;
        for j in 0..m {
            sum += gru.input_weights[n + j * stride + i] as f32 * input[j];
        }
        for j in 0..n {
            sum += gru.recurrent_weights[n + j * stride + i] as f32 * state[j];
        }
        r[i] = sigmoid_approx(WEIGHTS_SCALE * sum);
    }
    // Sortie.
    for i in 0..n {
        let mut sum = gru.bias[2 * n + i] as f32;
        for j in 0..m {
            sum += gru.input_weights[2 * n + j * stride + i] as f32 * input[j];
        }
        for j in 0..n {
            sum += gru.recurrent_weights[2 * n + j * stride + i] as f32 * state[j] * r[j];
        }
        let sum = activate(gru.activation, WEIGHTS_SCALE * sum);
        h[i] = z[i] * state[i] + (1.0 - z[i]) * sum;
    }
    state[..n].copy_from_slice(&h[..n]);
}

/// `compute_rnn` : gains des 22 bandes et probabilité de voix.
pub fn compute_rnn(rnn: &mut RnnState, gains: &mut [f32], vad: &mut f32, input: &[f32]) {
    let mut dense_out = [0f32; MAX_NEURONS];
    let mut noise_input = [0f32; MAX_NEURONS * 3];
    let mut denoise_input = [0f32; MAX_NEURONS * 3];
    let dense = model::INPUT_DENSE.nb_neurons;
    let vad_n = model::VAD_GRU.nb_neurons;
    let noise_n = model::NOISE_GRU.nb_neurons;

    compute_dense(&model::INPUT_DENSE, &mut dense_out, input);
    compute_gru(&model::VAD_GRU, &mut rnn.vad_gru_state, &dense_out);
    compute_dense(&model::VAD_OUTPUT, std::slice::from_mut(vad), &rnn.vad_gru_state);

    noise_input[..dense].copy_from_slice(&dense_out[..dense]);
    noise_input[dense..dense + vad_n].copy_from_slice(&rnn.vad_gru_state);
    noise_input[dense + vad_n..dense + vad_n + INPUT_SIZE].copy_from_slice(&input[..INPUT_SIZE]);
    compute_gru(&model::NOISE_GRU, &mut rnn.noise_gru_state, &noise_input);

    denoise_input[..vad_n].copy_from_slice(&rnn.vad_gru_state);
    denoise_input[vad_n..vad_n + noise_n].copy_from_slice(&rnn.noise_gru_state);
    denoise_input[vad_n + noise_n..vad_n + noise_n + INPUT_SIZE].copy_from_slice(&input[..INPUT_SIZE]);
    compute_gru(&model::DENOISE_GRU, &mut rnn.denoise_gru_state, &denoise_input);
    compute_dense(&model::DENOISE_OUTPUT, gains, &rnn.denoise_gru_state);
}
