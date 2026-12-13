//! BART-large-MNLI zero-shot classifier in pure Rust (candle). Feature `zeroshot`.
//!
//! Re-implements `BartForSequenceClassification` (post-LN encoder/decoder, learned positions with
//! offset 2, classification head on the last `</s>` of the decoder) and the HuggingFace
//! `zero-shot-classification` pipeline (hypothesis template, entailment-vs-contradiction softmax).
use crate::classifier::Scorer;
use anyhow::{Context, Result, anyhow, bail};
use candle_core::{D, DType, Device, IndexOp, Tensor};
use candle_nn::{LayerNorm, Linear, Module, VarBuilder, ops::softmax};
use std::path::{Path, PathBuf};
use tokenizers::Tokenizer;

const D_MODEL: usize = 1024;
const HEADS: usize = 16;
const LAYERS: usize = 12;
const EOS: u32 = 2;
const PAD: u32 = 1;
/// BART's position-embedding limit.
const MAX_LEN: usize = 1024;

struct Attn {
    q: Linear,
    k: Linear,
    v: Linear,
    o: Linear,
}

fn lin(vb: VarBuilder, i: usize, o: usize) -> Result<Linear> {
    Ok(candle_nn::linear(i, o, vb)?)
}
fn ln(vb: VarBuilder) -> Result<LayerNorm> {
    Ok(candle_nn::layer_norm(D_MODEL, 1e-5, vb)?)
}

impl Attn {
    fn load(vb: VarBuilder) -> Result<Self> {
        Ok(Self {
            q: lin(vb.pp("q_proj"), D_MODEL, D_MODEL)?,
            k: lin(vb.pp("k_proj"), D_MODEL, D_MODEL)?,
            v: lin(vb.pp("v_proj"), D_MODEL, D_MODEL)?,
            o: lin(vb.pp("out_proj"), D_MODEL, D_MODEL)?,
        })
    }

    /// `mask`: additive, broadcastable to (b, heads, tq, tk).
    fn forward(&self, x: &Tensor, kv: &Tensor, mask: &Tensor) -> Result<Tensor> {
        let (b, tq, _) = x.dims3()?;
        let tk = kv.dim(1)?;
        let hd = D_MODEL / HEADS;
        let split = |t: Tensor, n: usize| -> Result<Tensor> {
            Ok(t.reshape((b, n, HEADS, hd))?
                .transpose(1, 2)?
                .contiguous()?)
        };
        let q = split((self.q.forward(x)? * (hd as f64).powf(-0.5))?, tq)?;
        let k = split(self.k.forward(kv)?, tk)?;
        let v = split(self.v.forward(kv)?, tk)?;
        let scores = q.matmul(&k.transpose(2, 3)?)?.broadcast_add(mask)?;
        let p = softmax(&scores, D::Minus1)?;
        let ctx = p
            .matmul(&v)?
            .transpose(1, 2)?
            .contiguous()?
            .reshape((b, tq, D_MODEL))?;
        Ok(self.o.forward(&ctx)?)
    }
}

struct Layer {
    self_attn: Attn,
    self_ln: LayerNorm,
    cross: Option<(Attn, LayerNorm)>,
    fc1: Linear,
    fc2: Linear,
    final_ln: LayerNorm,
}

impl Layer {
    fn load(vb: VarBuilder, decoder: bool) -> Result<Self> {
        Ok(Self {
            self_attn: Attn::load(vb.pp("self_attn"))?,
            self_ln: ln(vb.pp("self_attn_layer_norm"))?,
            cross: if decoder {
                Some((
                    Attn::load(vb.pp("encoder_attn"))?,
                    ln(vb.pp("encoder_attn_layer_norm"))?,
                ))
            } else {
                None
            },
            fc1: lin(vb.pp("fc1"), D_MODEL, 4096)?,
            fc2: lin(vb.pp("fc2"), 4096, D_MODEL)?,
            final_ln: ln(vb.pp("final_layer_norm"))?,
        })
    }

    fn forward(
        &self,
        x: &Tensor,
        self_mask: &Tensor,
        enc: Option<(&Tensor, &Tensor)>,
    ) -> Result<Tensor> {
        let mut h = self
            .self_ln
            .forward(&(x + self.self_attn.forward(x, x, self_mask)?)?)?;
        if let (Some((a, l)), Some((e, em))) = (&self.cross, enc) {
            h = l.forward(&(&h + a.forward(&h, e, em)?)?)?;
        }
        let f = self.fc2.forward(&self.fc1.forward(&h)?.gelu_erf()?)?;
        Ok(self.final_ln.forward(&(h + f)?)?)
    }
}

pub struct Bart {
    shared: candle_nn::Embedding,
    enc_pos: Tensor,
    dec_pos: Tensor,
    enc_ln: LayerNorm,
    dec_ln: LayerNorm,
    enc: Vec<Layer>,
    dec: Vec<Layer>,
    head_dense: Linear,
    head_out: Linear,
    dev: Device,
}

impl Bart {
    pub fn load(weights: &Path) -> Result<Self> {
        let dev = Device::Cpu;
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DType::F32, &dev)? };
        let m = vb.pp("model");
        let mut enc = vec![];
        let mut dec = vec![];
        for i in 0..LAYERS {
            enc.push(Layer::load(m.pp(format!("encoder.layers.{i}")), false)?);
            dec.push(Layer::load(m.pp(format!("decoder.layers.{i}")), true)?);
        }
        Ok(Self {
            shared: candle_nn::embedding(50265, D_MODEL, m.pp("shared"))?,
            enc_pos: m.get((1026, D_MODEL), "encoder.embed_positions.weight")?,
            dec_pos: m.get((1026, D_MODEL), "decoder.embed_positions.weight")?,
            enc_ln: ln(m.pp("encoder.layernorm_embedding"))?,
            dec_ln: ln(m.pp("decoder.layernorm_embedding"))?,
            enc,
            dec,
            head_dense: lin(vb.pp("classification_head.dense"), D_MODEL, D_MODEL)?,
            head_out: lin(vb.pp("classification_head.out_proj"), D_MODEL, 3)?,
            dev,
        })
    }

    fn embed(&self, ids: &Tensor, pos: &Tensor, ln: &LayerNorm) -> Result<Tensor> {
        let t = ids.dim(1)?;
        let p = pos.narrow(0, 2, t)?.unsqueeze(0)?;
        Ok(ln.forward(&self.shared.forward(ids)?.broadcast_add(&p)?)?)
    }

    /// `ids`/`mask`: (batch, seq) token ids (padded with 1) and attention mask (1/0). Returns (batch, 3) logits.
    pub fn logits(&self, ids: &[Vec<u32>], mask: &[Vec<u32>]) -> Result<Tensor> {
        let (b, t) = (ids.len(), ids[0].len());
        let flat = |v: &[Vec<u32>]| Tensor::from_vec(v.concat(), (b, t), &self.dev);
        let input = flat(ids)?;
        let m = flat(mask)?.to_dtype(DType::F32)?;
        let neg = ((1.0 - m)? * -1e9)?; // (b, t)
        let enc_mask = neg.reshape((b, 1, 1, t))?;
        let mut x = self.embed(&input, &self.enc_pos, &self.enc_ln)?;
        for l in &self.enc {
            x = l.forward(&x, &enc_mask, None)?;
        }
        // decoder input: shift right, start with EOS
        let shifted: Vec<Vec<u32>> = ids
            .iter()
            .map(|r| {
                std::iter::once(EOS)
                    .chain(r[..t - 1].iter().copied())
                    .collect()
            })
            .collect();
        let dec_in = flat(&shifted)?;
        let causal: Vec<f32> = (0..t * t)
            .map(|i| if i % t > i / t { -1e9 } else { 0.0 })
            .collect();
        let causal = Tensor::from_vec(causal, (1, 1, t, t), &self.dev)?;
        let mut h = self.embed(&dec_in, &self.dec_pos, &self.dec_ln)?;
        for l in &self.dec {
            h = l.forward(&h, &causal, Some((&x, &enc_mask)))?;
        }
        // last </s> per row
        let mut rows = vec![];
        for (i, r) in ids.iter().enumerate() {
            let last = r
                .iter()
                .rposition(|&x| x == EOS)
                .ok_or_else(|| anyhow!("no </s> in input"))?;
            rows.push(h.i((i, last))?);
        }
        let rep = Tensor::stack(&rows, 0)?;
        Ok(self
            .head_out
            .forward(&self.head_dense.forward(&rep)?.tanh()?)?)
    }
}

/// Zero-shot scorer: HF pipeline semantics with `multi_label=True`.
pub struct BartZeroShot {
    model: Bart,
    tok: Tokenizer,
    pub template: String,
}

impl BartZeroShot {
    /// `dir` holds `model.safetensors` and `tokenizer.json`.
    pub fn load(dir: &Path) -> Result<Self> {
        let tok = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| anyhow!("{e}"))?;
        Ok(Self {
            model: Bart::load(&dir.join("model.safetensors"))?,
            tok,
            template: "This example is {}.".into(),
        })
    }

    /// `HVAC_BART_DIR`, else the HuggingFace cache snapshot of `facebook/bart-large-mnli`.
    pub fn find_model_dir() -> Option<PathBuf> {
        if let Ok(d) = std::env::var("HVAC_BART_DIR") {
            return Some(d.into());
        }
        let home = std::env::var("HF_HOME")
            .map(PathBuf::from)
            .ok()
            .or_else(|| {
                std::env::var("USERPROFILE")
                    .or_else(|_| std::env::var("HOME"))
                    .ok()
                    .map(|h| PathBuf::from(h).join(".cache/huggingface"))
            })?;
        let snaps = home.join("hub/models--facebook--bart-large-mnli/snapshots");
        std::fs::read_dir(snaps)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.join("model.safetensors").exists())
    }

    pub fn from_default_location() -> Result<Self> {
        let d = Self::find_model_dir().context("bart-large-mnli not found; set HVAC_BART_DIR")?;
        Self::load(&d)
    }
}

impl Scorer for BartZeroShot {
    fn score(&self, text: &str, labels: &[&str]) -> Result<Vec<(String, f64)>> {
        if labels.is_empty() {
            bail!("no labels");
        }
        let pairs: Vec<_> = labels
            .iter()
            .map(|l| (text.to_string(), self.template.replace("{}", l)))
            .collect();
        let encs = self
            .tok
            .encode_batch(
                pairs
                    .into_iter()
                    .map(tokenizers::EncodeInput::from)
                    .collect::<Vec<_>>(),
                true,
            )
            .map_err(|e| anyhow!("{e}"))?;
        let t = encs
            .iter()
            .map(|e| e.get_ids().len())
            .max()
            .unwrap()
            .min(MAX_LEN);
        let (mut ids, mut mask) = (vec![], vec![]);
        for e in &encs {
            let mut i = truncate_first(e.get_ids(), &e.get_sequence_ids(), MAX_LEN);
            let mut m = vec![1u32; i.len()];
            i.resize(t, PAD);
            m.resize(t, 0);
            ids.push(i);
            mask.push(m);
        }
        let logits = self.model.logits(&ids, &mask)?;
        // entailment (2) vs contradiction (0), softmax over the pair
        let pair = Tensor::stack(&[logits.i((.., 0))?, logits.i((.., 2))?], 1)?;
        let probs = softmax(&pair, D::Minus1)?.i((.., 1))?.to_vec1::<f32>()?;
        let mut v: Vec<(String, f64)> = labels
            .iter()
            .zip(probs)
            .map(|(l, p)| (l.to_string(), p as f64))
            .collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        Ok(v)
    }
}

/// Cut an encoded `<s> text </s></s> hypothesis </s>` pair to `max` ids by trimming the end of the
/// first sequence only (HF `truncation="only_first"`), so the separators and hypothesis survive.
fn truncate_first(ids: &[u32], seq: &[Option<usize>], max: usize) -> Vec<u32> {
    let excess = ids.len().saturating_sub(max);
    let first: Vec<usize> = (0..seq.len()).filter(|&i| seq[i] == Some(0)).collect();
    if excess == 0 || seq.len() != ids.len() || first.len() < excess {
        return ids.iter().copied().take(max).collect();
    }
    let cut = first[first.len() - excess]..=first[first.len() - 1];
    ids.iter()
        .enumerate()
        .filter(|(i, _)| !cut.contains(i))
        .map(|(_, &id)| id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_the_hypothesis_and_separators() {
        // <s> premise(2000) </s> </s> hypothesis(5) </s>, laid out like the HF tokenizer's pair encoding.
        let (n_text, hyp) = (2000usize, [50u32, 51, 52, 53, 54]);
        let mut ids = vec![0u32];
        let mut seq = vec![None];
        ids.extend((0..n_text).map(|i| 100 + i as u32));
        seq.extend(std::iter::repeat_n(Some(0), n_text));
        ids.extend([EOS, EOS]);
        seq.extend([None, None]);
        ids.extend(hyp);
        seq.extend(std::iter::repeat_n(Some(1), hyp.len()));
        ids.push(EOS);
        seq.push(None);

        let out = truncate_first(&ids, &seq, MAX_LEN);
        assert_eq!(out.len(), MAX_LEN);
        assert_eq!(out[0], 0, "<s> kept");
        let tail = &out[MAX_LEN - 8..];
        assert_eq!(
            tail,
            &[EOS, EOS, 50, 51, 52, 53, 54, EOS],
            "separators + hypothesis kept"
        );
        assert_eq!(
            out[MAX_LEN - 9],
            100 + (MAX_LEN - 10) as u32,
            "premise cut from its end"
        );

        // Short pairs are untouched.
        assert_eq!(
            truncate_first(&ids[..10], &seq[..10], MAX_LEN),
            ids[..10].to_vec()
        );
    }
}
