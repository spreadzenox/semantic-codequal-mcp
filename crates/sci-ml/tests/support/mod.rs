#![allow(dead_code)]

use std::path::Path;

pub const FEATURE_DIM: usize = 328;

fn varint(output: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            output.push(byte);
            break;
        }
        output.push(byte | 0x80);
    }
}

fn key(output: &mut Vec<u8>, field: u32, wire: u8) {
    varint(output, u64::from(field) << 3 | u64::from(wire));
}

fn field_varint(output: &mut Vec<u8>, field: u32, value: u64) {
    key(output, field, 0);
    varint(output, value);
}

fn field_bytes(output: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    key(output, field, 2);
    varint(output, bytes.len() as u64);
    output.extend_from_slice(bytes);
}

fn field_string(output: &mut Vec<u8>, field: u32, text: &str) {
    field_bytes(output, field, text.as_bytes());
}

#[derive(Clone)]
pub enum Attr {
    Int(i64),
    Float(f32),
    String(String),
}

#[derive(Clone)]
pub struct Node {
    pub op_type: String,
    pub name: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub attrs: Vec<(String, Attr)>,
}

impl Node {
    pub fn new(op_type: &str, name: &str, inputs: &[&str], outputs: &[&str]) -> Self {
        Self {
            op_type: op_type.into(),
            name: name.into(),
            inputs: inputs.iter().map(|value| (*value).into()).collect(),
            outputs: outputs.iter().map(|value| (*value).into()).collect(),
            attrs: Vec::new(),
        }
    }

    pub fn attr(mut self, name: &str, value: Attr) -> Self {
        self.attrs.push((name.into(), value));
        self
    }

    fn encode(&self) -> Vec<u8> {
        let mut output = Vec::new();
        for input in &self.inputs {
            field_string(&mut output, 1, input);
        }
        for item in &self.outputs {
            field_string(&mut output, 2, item);
        }
        field_string(&mut output, 3, &self.name);
        field_string(&mut output, 4, &self.op_type);
        for (name, value) in &self.attrs {
            let mut attr = Vec::new();
            field_string(&mut attr, 1, name);
            match value {
                Attr::Int(number) => {
                    field_varint(&mut attr, 3, *number as u64);
                    field_varint(&mut attr, 20, 2);
                }
                Attr::Float(number) => {
                    key(&mut attr, 2, 5);
                    attr.extend_from_slice(&number.to_le_bytes());
                    field_varint(&mut attr, 20, 1);
                }
                Attr::String(text) => {
                    field_string(&mut attr, 4, text);
                    field_varint(&mut attr, 20, 3);
                }
            }
            field_bytes(&mut output, 5, &attr);
        }
        output
    }
}

#[derive(Clone)]
pub enum TensorData {
    F32(Vec<f32>),
    I64(Vec<i64>),
}

#[derive(Clone)]
pub struct Tensor {
    pub name: String,
    pub dims: Vec<i64>,
    pub data: TensorData,
}

impl Tensor {
    pub fn f32(name: &str, dims: &[usize], data: &[f32]) -> Self {
        let expected: usize = dims.iter().product();
        assert_eq!(data.len(), expected, "tensor {name} data length");
        Self {
            name: name.into(),
            dims: dims.iter().map(|dim| *dim as i64).collect(),
            data: TensorData::F32(data.to_vec()),
        }
    }

    pub fn i64(name: &str, dims: &[usize], data: &[i64]) -> Self {
        let expected: usize = dims.iter().product();
        assert_eq!(data.len(), expected, "tensor {name} data length");
        Self {
            name: name.into(),
            dims: dims.iter().map(|dim| *dim as i64).collect(),
            data: TensorData::I64(data.to_vec()),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut output = Vec::new();
        for dim in &self.dims {
            field_varint(&mut output, 1, *dim as u64);
        }
        match &self.data {
            TensorData::F32(values) => {
                field_varint(&mut output, 2, 1);
                let mut bytes = Vec::with_capacity(values.len() * 4);
                for value in values {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                field_bytes(&mut output, 9, &bytes);
            }
            TensorData::I64(values) => {
                field_varint(&mut output, 2, 7);
                for value in values {
                    field_varint(&mut output, 7, *value as u64);
                }
            }
        }
        field_string(&mut output, 8, &self.name);
        output
    }
}

#[derive(Clone)]
pub struct ValueInfo {
    pub name: String,
    pub shape: Vec<i64>,
    pub elem_type: i64,
}

impl ValueInfo {
    pub fn f32(name: &str, shape: &[usize]) -> Self {
        Self {
            name: name.into(),
            shape: shape.iter().map(|dim| *dim as i64).collect(),
            elem_type: 1,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut output = Vec::new();
        field_string(&mut output, 1, &self.name);
        let mut dims = Vec::new();
        for dim in &self.shape {
            let mut dimension = Vec::new();
            field_varint(&mut dimension, 1, *dim as u64);
            field_bytes(&mut dims, 1, &dimension);
        }
        let mut tensor = Vec::new();
        field_varint(&mut tensor, 1, self.elem_type as u64);
        field_bytes(&mut tensor, 2, &dims);
        let mut ty = Vec::new();
        field_bytes(&mut ty, 1, &tensor);
        field_bytes(&mut output, 2, &ty);
        output
    }
}

pub struct ModelBuilder {
    pub nodes: Vec<Node>,
    pub initializers: Vec<Tensor>,
    pub inputs: Vec<ValueInfo>,
    pub outputs: Vec<ValueInfo>,
    pub opset: u32,
}

impl ModelBuilder {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            initializers: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            opset: 17,
        }
    }

    pub fn node(mut self, node: Node) -> Self {
        self.nodes.push(node);
        self
    }

    pub fn init(mut self, tensor: Tensor) -> Self {
        self.initializers.push(tensor);
        self
    }

    pub fn input(mut self, value: ValueInfo) -> Self {
        self.inputs.push(value);
        self
    }

    pub fn output(mut self, value: ValueInfo) -> Self {
        self.outputs.push(value);
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let mut graph = Vec::new();
        for node in &self.nodes {
            field_bytes(&mut graph, 1, &node.encode());
        }
        field_string(&mut graph, 2, "sci-ml-test-graph");
        for tensor in &self.initializers {
            field_bytes(&mut graph, 5, &tensor.encode());
        }
        for input in &self.inputs {
            field_bytes(&mut graph, 11, &input.encode());
        }
        for output in &self.outputs {
            field_bytes(&mut graph, 12, &output.encode());
        }
        let mut model = Vec::new();
        field_varint(&mut model, 1, 8);
        field_string(&mut model, 2, "sci-ml-tests");
        field_bytes(&mut model, 7, &graph);
        let mut opset = Vec::new();
        field_varint(&mut opset, 2, u64::from(self.opset));
        field_bytes(&mut model, 8, &opset);
        model
    }
}

pub fn weight(seed: u32, i: usize, j: usize) -> f32 {
    let value = (i.wrapping_mul(37) + j.wrapping_mul(53) + (seed as usize) * 11) % 29;
    (value as f32 - 14.0) / 290.0
}

pub fn project_weights() -> Vec<f32> {
    let mut weights = Vec::with_capacity(768 * 128);
    for i in 0..768 {
        for j in 0..128 {
            weights.push(weight(1, i, j));
        }
    }
    weights
}

pub fn project_bias() -> Vec<f32> {
    (0..128).map(|j| weight(2, 0, j)).collect()
}

pub fn pair_weights() -> Vec<f32> {
    let mut weights = Vec::with_capacity(336 * 2);
    for i in 0..336 {
        for j in 0..2 {
            weights.push(weight(3, i, j));
        }
    }
    weights
}

pub fn pair_bias() -> Vec<f32> {
    vec![weight(4, 0, 0), weight(4, 1, 0)]
}

pub fn site_weights() -> Vec<f32> {
    let mut weights = Vec::with_capacity(32 * 64);
    for i in 0..32 {
        for j in 0..64 {
            weights.push(weight(5, i, j));
        }
    }
    weights
}

pub fn site_bias() -> Vec<f32> {
    (0..64).map(|j| weight(6, 0, j)).collect()
}

pub fn cost_w1() -> Vec<f32> {
    let mut weights = Vec::with_capacity(256 * 32);
    for i in 0..256 {
        for j in 0..32 {
            weights.push(weight(7, i, j));
        }
    }
    weights
}

pub fn cost_b1() -> Vec<f32> {
    (0..32).map(|j| weight(8, 0, j)).collect()
}

pub fn cost_w2() -> Vec<f32> {
    let mut weights = Vec::with_capacity(32 * 14);
    for i in 0..32 {
        for j in 0..14 {
            weights.push(weight(9, i, j));
        }
    }
    weights
}

pub fn cost_b2() -> Vec<f32> {
    (0..14).map(|j| weight(10, 0, j)).collect()
}

pub fn cost_wctx() -> Vec<f32> {
    let mut weights = Vec::with_capacity(8 * 14);
    for i in 0..8 {
        for j in 0..14 {
            weights.push(weight(11, i, j));
        }
    }
    weights
}

pub fn cost_bctx() -> Vec<f32> {
    (0..14).map(|j| weight(12, 0, j)).collect()
}

pub fn cost_wq() -> Vec<f32> {
    let mut weights = Vec::with_capacity(256 * 15);
    for i in 0..256 {
        for j in 0..15 {
            weights.push(weight(13, i, j));
        }
    }
    weights
}

pub fn cost_bq() -> Vec<f32> {
    (0..15).map(|j| weight(14, 0, j)).collect()
}

pub fn cost_wf() -> Vec<f32> {
    let mut weights = Vec::with_capacity(8 * 2);
    for i in 0..8 {
        for j in 0..2 {
            weights.push(weight(15, i, j));
        }
    }
    weights
}

pub fn cost_bf() -> Vec<f32> {
    vec![weight(16, 0, 0), weight(16, 1, 0)]
}

pub fn project_model() -> Vec<u8> {
    ModelBuilder::new()
        .input(ValueInfo::f32("embedding", &[1, 768]))
        .output(ValueInfo::f32("projected", &[1, 128]))
        .init(Tensor::f32("W_proj", &[768, 128], &project_weights()))
        .init(Tensor::f32("B_proj", &[1, 128], &project_bias()))
        .node(Node::new(
            "Gemm",
            "project_gemm",
            &["embedding", "W_proj", "B_proj"],
            &["projected"],
        ))
        .build()
}

pub fn pair_model() -> Vec<u8> {
    ModelBuilder::new()
        .input(ValueInfo::f32("x", &[1, 328]))
        .input(ValueInfo::f32("valid", &[1, 328]))
        .input(ValueInfo::f32("modalities", &[1, 8]))
        .output(ValueInfo::f32("logits", &[1, 2]))
        .init(Tensor::f32("W_pair", &[336, 2], &pair_weights()))
        .init(Tensor::f32("B_pair", &[1, 2], &pair_bias()))
        .init(Tensor::i64("shape_pair", &[2], &[1, 2]))
        .node(Node::new("Mul", "mask_x", &["x", "valid"], &["xv"]))
        .node(
            Node::new(
                "Concat",
                "concat_modalities",
                &["xv", "modalities"],
                &["feat"],
            )
            .attr("axis", Attr::Int(1)),
        )
        .node(Node::new(
            "Gemm",
            "pair_gemm",
            &["feat", "W_pair", "B_pair"],
            &["logits_raw"],
        ))
        .node(Node::new(
            "Reshape",
            "pair_reshape",
            &["logits_raw", "shape_pair"],
            &["logits"],
        ))
        .build()
}

pub fn site_model() -> Vec<u8> {
    ModelBuilder::new()
        .input(ValueInfo::f32("site", &[1, 32]))
        .input(ValueInfo::f32("valid", &[1, 32]))
        .output(ValueInfo::f32("hidden", &[1, 64]))
        .init(Tensor::f32("W_site", &[32, 64], &site_weights()))
        .init(Tensor::f32("B_site", &[1, 64], &site_bias()))
        .node(Node::new("Mul", "mask_site", &["site", "valid"], &["sv"]))
        .node(Node::new(
            "Gemm",
            "site_gemm",
            &["sv", "W_site", "B_site"],
            &["h0"],
        ))
        .node(Node::new("Relu", "site_relu", &["h0"], &["hidden"]))
        .build()
}

pub fn cost_model() -> Vec<u8> {
    ModelBuilder::new()
        .input(ValueInfo::f32("pooled", &[1, 256]))
        .input(ValueInfo::f32("context", &[1, 8]))
        .input(ValueInfo::f32("valid", &[1, 8]))
        .output(ValueInfo::f32("classes", &[1, 2, 7]))
        .output(ValueInfo::f32("quantiles", &[1, 5, 3]))
        .output(ValueInfo::f32("flags", &[1, 2]))
        .init(Tensor::f32("W_c1", &[256, 32], &cost_w1()))
        .init(Tensor::f32("B_c1", &[1, 32], &cost_b1()))
        .init(Tensor::f32("W_c2", &[32, 14], &cost_w2()))
        .init(Tensor::f32("B_c2", &[1, 14], &cost_b2()))
        .init(Tensor::f32("W_ctx", &[8, 14], &cost_wctx()))
        .init(Tensor::f32("B_ctx", &[1, 14], &cost_bctx()))
        .init(Tensor::f32("W_q", &[256, 15], &cost_wq()))
        .init(Tensor::f32("B_q", &[1, 15], &cost_bq()))
        .init(Tensor::f32("W_f", &[8, 2], &cost_wf()))
        .init(Tensor::f32("B_f", &[1, 2], &cost_bf()))
        .init(Tensor::i64("shape_classes", &[3], &[1, 2, 7]))
        .init(Tensor::i64("shape_quantiles", &[3], &[1, 5, 3]))
        .node(Node::new(
            "Gemm",
            "cost_hidden",
            &["pooled", "W_c1", "B_c1"],
            &["h0"],
        ))
        .node(Node::new("Relu", "cost_relu", &["h0"], &["hidden"]))
        .node(Node::new(
            "Gemm",
            "cost_classes_a",
            &["hidden", "W_c2", "B_c2"],
            &["classes_a"],
        ))
        .node(Node::new(
            "Mul",
            "cost_mask_ctx",
            &["context", "valid"],
            &["ctx_valid"],
        ))
        .node(Node::new(
            "Gemm",
            "cost_classes_b",
            &["ctx_valid", "W_ctx", "B_ctx"],
            &["classes_b"],
        ))
        .node(Node::new(
            "Add",
            "cost_classes_add",
            &["classes_a", "classes_b"],
            &["classes_raw"],
        ))
        .node(Node::new(
            "Reshape",
            "cost_classes_reshape",
            &["classes_raw", "shape_classes"],
            &["classes"],
        ))
        .node(Node::new(
            "Gemm",
            "cost_quantiles_gemm",
            &["pooled", "W_q", "B_q"],
            &["quantiles_raw"],
        ))
        .node(Node::new(
            "Reshape",
            "cost_quantiles_reshape",
            &["quantiles_raw", "shape_quantiles"],
            &["quantiles"],
        ))
        .node(Node::new(
            "Gemm",
            "cost_flags_gemm",
            &["ctx_valid", "W_f", "B_f"],
            &["flags"],
        ))
        .build()
}

pub fn feature_names() -> Vec<String> {
    let mut names = Vec::new();
    for group in ["proj_diff", "proj_prod"] {
        for index in 0..128 {
            names.push(format!("{group}_{index}"));
        }
    }
    for index in 0..8 {
        names.push(format!("maxsim_{index}"));
    }
    for index in 0..16 {
        names.push(format!("blast_{index}"));
    }
    for index in 0..24 {
        names.push(format!("ir_{index}"));
    }
    for index in 0..24 {
        names.push(format!("quality_{index}"));
    }
    names
}

pub fn features_json(mean: &[f32], std: &[f32]) -> String {
    let dimensions = serde_json::json!({
        "x": 328,
        "embeddings": 768,
        "projected": 128,
        "maxsim": 8,
        "blast": 16,
        "ir": 24,
        "quality": 24,
        "modalities": 8,
        "site": 32,
        "hidden": 64,
        "pooled": 256,
        "context": 8,
        "classes": 7,
        "quantiles": 5,
        "flags": 2
    });
    serde_json::json!({
        "version": "F1/1",
        "feature_names": feature_names(),
        "dimensions": dimensions,
        "mean": mean,
        "std": std,
    })
    .to_string()
}

pub fn calibration_json(audit_passed: bool, q_pair: [f32; 4], q_cost: [f32; 5]) -> String {
    serde_json::json!({
        "abi": 1,
        "opset": 17,
        "normalizer_version": "N1/1",
        "blast_version": 1,
        "cost_catalog": "sci-cost-catalog/1.0.0",
        "encoder_sha256": "a".repeat(64),
        "split_sha256": "b".repeat(64),
        "alpha": 0.05,
        "routes": {
            "full-fp32": {
                "temperature": 1.0,
                "temperature_f": 1.0,
                "tau": 0.9,
                "max_f": 0.2,
                "q_pair_r0_r3": q_pair,
                "q_cost": q_cost,
                "audit_passed": audit_passed
            }
        }
    })
    .to_string()
}

pub fn write_bundle(
    dir: &Path,
    mean: &[f32],
    std: &[f32],
    audit_passed: bool,
    q_pair: [f32; 4],
    q_cost: [f32; 5],
) {
    std::fs::create_dir_all(dir).expect("create bundle dir");
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("features.json", features_json(mean, std).into_bytes()),
        (
            "calibration.json",
            calibration_json(audit_passed, q_pair, q_cost).into_bytes(),
        ),
        ("project.onnx", project_model()),
        ("pair.onnx", pair_model()),
        ("site.onnx", site_model()),
        ("cost.onnx", cost_model()),
    ];
    let mut manifest_files = Vec::new();
    for (name, bytes) in &files {
        std::fs::write(dir.join(name), bytes).expect("write bundle file");
        manifest_files.push(serde_json::json!({
            "path": name,
            "size_bytes": bytes.len(),
            "sha256": sci_ml::config::sha256_hex(bytes)
        }));
    }
    let manifest = serde_json::json!({
        "model_name": "sci-test-v1",
        "artifact_type": "onnx",
        "ir_version": "1",
        "git_commit": "test-commit",
        "created_at_utc": "2026-12-15T00:00:00Z",
        "files": manifest_files,
        "metrics": {"ece": 0.0}
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest");
}

pub mod v2;
