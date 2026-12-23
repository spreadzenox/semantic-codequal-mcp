//! Minimal ONNX opset-17 validation plus a fixed-signature tract-onnx wrapper.

use crate::error::ModelError;
use std::sync::Arc;
use tract_onnx::prelude::*;

const ALLOWED_OPERATORS: [&str; 6] = ["Gemm", "Add", "Mul", "Concat", "Relu", "Reshape"];
const EXPECTED_OPSET: u32 = 17;

#[derive(Clone, Copy, Debug)]
pub struct ModelAbi {
    pub graph: &'static str,
    pub inputs: &'static [(&'static str, &'static [usize])],
    pub outputs: &'static [(&'static str, &'static [usize])],
}

pub const PROJECT_ABI: ModelAbi = ModelAbi {
    graph: "project.onnx",
    inputs: &[("embedding", &[1, 768])],
    outputs: &[("projected", &[1, 128])],
};

pub const PAIR_ABI: ModelAbi = ModelAbi {
    graph: "pair.onnx",
    inputs: &[
        ("x", &[1, 328]),
        ("valid", &[1, 328]),
        ("modalities", &[1, 8]),
    ],
    outputs: &[("logits", &[1, 2])],
};

pub const SITE_ABI: ModelAbi = ModelAbi {
    graph: "site.onnx",
    inputs: &[("site", &[1, 32]), ("valid", &[1, 32])],
    outputs: &[("hidden", &[1, 64])],
};

pub const COST_ABI: ModelAbi = ModelAbi {
    graph: "cost.onnx",
    inputs: &[
        ("pooled", &[1, 256]),
        ("context", &[1, 8]),
        ("valid", &[1, 8]),
    ],
    outputs: &[
        ("classes", &[1, 2, 7]),
        ("quantiles", &[1, 5, 3]),
        ("flags", &[1, 2]),
    ],
};

/// ABI v2 local span re-classifier (§4.1).
pub const SPAN_ABI: ModelAbi = ModelAbi {
    graph: "span.onnx",
    inputs: &[
        ("x", &[1, 328]),
        ("valid", &[1, 328]),
        ("modalities", &[1, 8]),
        ("span", &[1, 16]),
        ("span_valid", &[1, 16]),
    ],
    outputs: &[("span_logits", &[1, 3])],
};

/// ABI v2 site encoder: adds the per-site hotspot logit.
pub const SITE_V2_ABI: ModelAbi = ModelAbi {
    graph: "site.onnx",
    inputs: &[("site", &[1, 32]), ("valid", &[1, 32])],
    outputs: &[("hidden", &[1, 64]), ("hotspot_logit", &[1, 1])],
};

/// ABI v2 cost head. Inputs are unchanged from v1, but `flags` must read
/// `pooled` (checked behaviourally at load) and `action_logit` is added.
pub const COST_V2_ABI: ModelAbi = ModelAbi {
    graph: "cost.onnx",
    inputs: &[
        ("pooled", &[1, 256]),
        ("context", &[1, 8]),
        ("valid", &[1, 8]),
    ],
    outputs: &[
        ("classes", &[1, 2, 7]),
        ("quantiles", &[1, 5, 3]),
        ("flags", &[1, 2]),
        ("action_logit", &[1, 1]),
    ],
};

#[derive(Clone)]
struct ValueInfo {
    name: String,
    elem_type: i64,
    shape: Vec<i64>,
}

struct GraphInfo {
    nodes: usize,
    initializers: Vec<String>,
    inputs: Vec<ValueInfo>,
    outputs: Vec<ValueInfo>,
}

struct Pb<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Pb<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn done(&self) -> bool {
        self.position >= self.data.len()
    }

    fn varint(&mut self) -> Result<u64, String> {
        let mut value = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            if self.position >= self.data.len() {
                return Err("truncated varint".into());
            }
            let byte = self.data[self.position];
            self.position += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
        Err("varint too long".into())
    }

    fn key(&mut self) -> Result<(u32, u8), String> {
        let key = self.varint()?;
        let field = u32::try_from(key >> 3).map_err(|_| "field id overflow".to_string())?;
        let wire = (key & 0x7) as u8;
        Ok((field, wire))
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let length = usize::try_from(self.varint()?).map_err(|_| "length overflow".to_string())?;
        let end = self
            .position
            .checked_add(length)
            .ok_or_else(|| "length overflow".to_string())?;
        if end > self.data.len() {
            return Err("truncated length-delimited field".into());
        }
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn string(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| "invalid UTF-8".to_string())
    }

    fn skip(&mut self, wire: u8) -> Result<(), String> {
        match wire {
            0 => {
                self.varint()?;
            }
            1 => {
                if self.position + 8 > self.data.len() {
                    return Err("truncated fixed64".into());
                }
                self.position += 8;
            }
            2 => {
                self.bytes()?;
            }
            5 => {
                if self.position + 4 > self.data.len() {
                    return Err("truncated fixed32".into());
                }
                self.position += 4;
            }
            _ => return Err(format!("unsupported protobuf wire type {wire}")),
        }
        Ok(())
    }
}

pub fn validate_onnx(bytes: &[u8], abi: &ModelAbi) -> Result<(), ModelError> {
    let mut reader = Pb::new(bytes);
    let mut opset_seen = false;
    let mut opset_version = 0u32;
    let mut graph = None;
    while !reader.done() {
        let (field, wire) = reader.key().map_err(ModelError::OnnxInvalid)?;
        match (field, wire) {
            (8, 2) => {
                let slice = reader.bytes().map_err(ModelError::OnnxInvalid)?;
                let (domain, version) = parse_opset(slice).map_err(ModelError::OnnxInvalid)?;
                if !domain.is_empty() && domain != "ai.onnx" {
                    return Err(ModelError::OnnxInvalid(format!(
                        "disallowed opset domain {domain}"
                    )));
                }
                if version != i64::from(EXPECTED_OPSET) {
                    let actual = u32::try_from(version).unwrap_or(u32::MAX);
                    return Err(ModelError::OnnxOpset {
                        expected: EXPECTED_OPSET,
                        actual,
                    });
                }
                opset_seen = true;
                opset_version = EXPECTED_OPSET;
            }
            (7, 2) => {
                let slice = reader.bytes().map_err(ModelError::OnnxInvalid)?;
                graph = Some(parse_graph(slice).map_err(ModelError::OnnxInvalid)?);
            }
            (25, 2) => {
                let slice = reader.bytes().map_err(ModelError::OnnxInvalid)?;
                if !slice.is_empty() {
                    return Err(ModelError::OnnxInvalid(
                        "model-local functions are not allowed".into(),
                    ));
                }
            }
            _ => reader.skip(wire).map_err(ModelError::OnnxInvalid)?,
        }
    }
    if !opset_seen {
        return Err(ModelError::OnnxInvalid("missing opset_import".into()));
    }
    if opset_version != EXPECTED_OPSET {
        return Err(ModelError::OnnxOpset {
            expected: EXPECTED_OPSET,
            actual: opset_version,
        });
    }
    let graph = graph.ok_or_else(|| ModelError::OnnxInvalid("missing graph".into()))?;
    if graph.nodes == 0 {
        return Err(ModelError::OnnxInvalid("graph has no nodes".into()));
    }
    let initializer_names: std::collections::BTreeSet<&str> =
        graph.initializers.iter().map(String::as_str).collect();
    let inputs: Vec<&ValueInfo> = graph
        .inputs
        .iter()
        .filter(|input| !initializer_names.contains(input.name.as_str()))
        .collect();
    if inputs.len() != abi.inputs.len() {
        return Err(ModelError::OnnxInvalid(format!(
            "{}: expected {} runtime inputs, got {}",
            abi.graph,
            abi.inputs.len(),
            inputs.len()
        )));
    }
    for (actual, (name, shape)) in inputs.iter().zip(abi.inputs) {
        validate_value_info(actual, name, shape, abi.graph, "input")?;
    }
    if graph.outputs.len() != abi.outputs.len() {
        return Err(ModelError::OnnxInvalid(format!(
            "{}: expected {} outputs, got {}",
            abi.graph,
            abi.outputs.len(),
            graph.outputs.len()
        )));
    }
    for (actual, (name, shape)) in graph.outputs.iter().zip(abi.outputs) {
        validate_value_info(actual, name, shape, abi.graph, "output")?;
    }
    Ok(())
}

fn validate_value_info(
    info: &ValueInfo,
    name: &str,
    shape: &[usize],
    graph: &str,
    direction: &str,
) -> Result<(), ModelError> {
    if info.name != name {
        return Err(ModelError::OnnxInvalid(format!(
            "{graph}: expected {direction} {name}, got {}",
            info.name
        )));
    }
    if info.elem_type != 1 {
        return Err(ModelError::OnnxInvalid(format!(
            "{graph}: {name} must be FP32"
        )));
    }
    if info.shape.len() != shape.len()
        || info
            .shape
            .iter()
            .zip(shape)
            .any(|(actual, expected)| *actual != i64::try_from(*expected).unwrap_or(i64::MAX))
    {
        return Err(ModelError::OnnxInvalid(format!(
            "{graph}: {name} must have fixed shape {shape:?}, got {:?}",
            info.shape
        )));
    }
    Ok(())
}

fn parse_opset(slice: &[u8]) -> Result<(String, i64), String> {
    let mut reader = Pb::new(slice);
    let mut domain = String::new();
    let mut version = 0i64;
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 2) => domain = reader.string()?,
            (2, 0) => version = reader.varint()? as i64,
            _ => reader.skip(wire)?,
        }
    }
    Ok((domain, version))
}

fn parse_graph(slice: &[u8]) -> Result<GraphInfo, String> {
    let mut reader = Pb::new(slice);
    let mut nodes = 0usize;
    let mut initializers = Vec::new();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 2) => {
                let node = reader.bytes()?;
                parse_node(node)?;
                nodes += 1;
            }
            (5, 2) => {
                let tensor = reader.bytes()?;
                let name = parse_tensor(tensor)?;
                initializers.push(name);
            }
            (11, 2) => {
                let value = reader.bytes()?;
                inputs.push(parse_value_info(value)?);
            }
            (12, 2) => {
                let value = reader.bytes()?;
                outputs.push(parse_value_info(value)?);
            }
            (15, 2) => {
                return Err("sparse initializers are not allowed".into());
            }
            _ => reader.skip(wire)?,
        }
    }
    Ok(GraphInfo {
        nodes,
        initializers,
        inputs,
        outputs,
    })
}

fn parse_node(slice: &[u8]) -> Result<(), String> {
    let mut reader = Pb::new(slice);
    let mut op_type = String::new();
    let mut domain = String::new();
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (4, 2) => op_type = reader.string()?,
            (7, 2) => domain = reader.string()?,
            (5, 2) => {
                let attribute = reader.bytes()?;
                parse_attribute(attribute)?;
            }
            _ => reader.skip(wire)?,
        }
    }
    if !domain.is_empty() && domain != "ai.onnx" {
        return Err(format!("disallowed operator domain {domain}"));
    }
    if !ALLOWED_OPERATORS.contains(&op_type.as_str()) {
        return Err(format!("__operator__{op_type}"));
    }
    Ok(())
}

fn parse_attribute(slice: &[u8]) -> Result<(), String> {
    let mut reader = Pb::new(slice);
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (5, 2) | (10, 2) => {
                let tensor = reader.bytes()?;
                let _ = parse_tensor(tensor)?;
            }
            (6, 2) | (11, 2) => {
                let graph = reader.bytes()?;
                if !graph.is_empty() {
                    return Err("subgraph attributes are not allowed".into());
                }
            }
            _ => reader.skip(wire)?,
        }
    }
    Ok(())
}

fn parse_tensor(slice: &[u8]) -> Result<String, String> {
    let mut reader = Pb::new(slice);
    let mut name = String::new();
    let mut data_type = 0i64;
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 0) => {
                reader.varint()?;
            }
            (1, 2) => {
                let mut packed = Pb::new(reader.bytes()?);
                while !packed.done() {
                    packed.varint()?;
                }
            }
            (2, 0) => data_type = reader.varint()? as i64,
            (8, 2) => name = reader.string()?,
            (13, 2) => {
                let entry = reader.bytes()?;
                if !entry.is_empty() {
                    return Err("external tensor data is not allowed".into());
                }
            }
            (14, 0) => {
                if reader.varint()? == 1 {
                    return Err("external tensor data is not allowed".into());
                }
            }
            _ => reader.skip(wire)?,
        }
    }
    if !matches!(data_type, 1 | 6 | 7) {
        return Err(format!(
            "initializer {name} has unsupported data type {data_type}"
        ));
    }
    Ok(name)
}

fn parse_value_info(slice: &[u8]) -> Result<ValueInfo, String> {
    let mut reader = Pb::new(slice);
    let mut name = String::new();
    let mut elem_type = 0i64;
    let mut shape = Vec::new();
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 2) => name = reader.string()?,
            (2, 2) => {
                let (kind, dims) = parse_type(reader.bytes()?)?;
                elem_type = kind;
                shape = dims;
            }
            _ => reader.skip(wire)?,
        }
    }
    Ok(ValueInfo {
        name,
        elem_type,
        shape,
    })
}

fn parse_type(slice: &[u8]) -> Result<(i64, Vec<i64>), String> {
    let mut reader = Pb::new(slice);
    let mut elem_type = 0i64;
    let mut shape = Vec::new();
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 2) => {
                let mut tensor = Pb::new(reader.bytes()?);
                while !tensor.done() {
                    let (field, wire) = tensor.key()?;
                    match (field, wire) {
                        (1, 0) => elem_type = tensor.varint()? as i64,
                        (2, 2) => shape = parse_shape(tensor.bytes()?)?,
                        _ => tensor.skip(wire)?,
                    }
                }
            }
            _ => reader.skip(wire)?,
        }
    }
    Ok((elem_type, shape))
}

fn parse_shape(slice: &[u8]) -> Result<Vec<i64>, String> {
    let mut reader = Pb::new(slice);
    let mut dimensions = Vec::new();
    while !reader.done() {
        let (field, wire) = reader.key()?;
        match (field, wire) {
            (1, 2) => {
                let mut dim = Pb::new(reader.bytes()?);
                let mut value = None;
                while !dim.done() {
                    let (field, wire) = dim.key()?;
                    match (field, wire) {
                        (1, 0) => value = Some(dim.varint()? as i64),
                        (2, 2) => {
                            let _ = dim.string()?;
                            return Err("symbolic dimensions are not allowed".into());
                        }
                        _ => dim.skip(wire)?,
                    }
                }
                dimensions.push(value.ok_or_else(|| "dimension missing value".to_string())?);
            }
            _ => reader.skip(wire)?,
        }
    }
    Ok(dimensions)
}

#[derive(Clone)]
pub(crate) struct OnnxGraph {
    runnable: Arc<TypedRunnableModel>,
    output_lengths: Vec<usize>,
}

impl OnnxGraph {
    pub(crate) fn load(bytes: &[u8], abi: &ModelAbi) -> Result<Self, ModelError> {
        // Validation converts operator violations into a tidy OnnxOperator error.
        match validate_onnx(bytes, abi) {
            Ok(()) => {}
            Err(ModelError::OnnxInvalid(reason)) if reason.starts_with("__operator__") => {
                return Err(ModelError::OnnxOperator(
                    reason
                        .strip_prefix("__operator__")
                        .unwrap_or(&reason)
                        .to_owned(),
                ));
            }
            Err(error) => return Err(error),
        }
        let model = tract_onnx::onnx()
            .model_for_read(&mut &bytes[..])
            .map_err(|error| ModelError::OnnxInvalid(format!("{}: {error}", abi.graph)))?
            .into_optimized()
            .map_err(|error| ModelError::OnnxInvalid(format!("{}: {error}", abi.graph)))?
            .into_runnable()
            .map_err(|error| ModelError::OnnxInvalid(format!("{}: {error}", abi.graph)))?;
        let output_lengths: Vec<usize> = abi
            .outputs
            .iter()
            .map(|(_, partial_shape)| partial_shape.iter().product())
            .collect();
        let graph = Self {
            runnable: model,
            output_lengths,
        };
        // Probe once at load time with zero tensors so unsupported runtime
        // kernels fail as model-unavailable instead of during a request.
        let inputs: Vec<TValue> = abi
            .inputs
            .iter()
            .map(|(name, shape)| {
                let length: usize = shape.iter().product();
                Tensor::from_shape(shape, &vec![0.0f32; length])
                    .map(Into::into)
                    .map_err(|error| {
                        ModelError::OnnxInvalid(format!("{}: input {name}: {error}", abi.graph))
                    })
            })
            .collect::<Result<_, _>>()?;
        let outputs = graph.run_raw(inputs)?;
        if outputs.len() != graph.output_lengths.len() {
            return Err(ModelError::OnnxInvalid(format!(
                "{}: expected {} outputs, got {}",
                abi.graph,
                graph.output_lengths.len(),
                outputs.len()
            )));
        }
        for (index, (output, expected)) in outputs.iter().zip(&graph.output_lengths).enumerate() {
            let view = output.to_plain_array_view::<f32>().map_err(|error| {
                ModelError::OnnxInvalid(format!("{}: output {index}: {error}", abi.graph))
            })?;
            if view.len() != *expected {
                return Err(ModelError::OnnxInvalid(format!(
                    "{}: output {index}: expected {expected} values, got {}",
                    abi.graph,
                    view.len()
                )));
            }
        }
        Ok(graph)
    }

    fn run_raw(&self, inputs: Vec<TValue>) -> Result<TVec<TValue>, ModelError> {
        let mut values = TVec::new();
        values.extend(inputs);
        self.runnable
            .run(values)
            .map_err(|error| ModelError::OnnxInvalid(format!("runtime failure: {error}")))
    }

    pub(crate) fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, ModelError> {
        if inputs.len() != self.runnable.model().inputs.len() {
            return Err(ModelError::InvalidInput(format!(
                "expected {} inputs, got {}",
                self.runnable.model().inputs.len(),
                inputs.len()
            )));
        }
        let mut tensors = Vec::with_capacity(inputs.len());
        for (shape, data) in inputs {
            let expected: usize = shape.iter().product();
            if data.len() != expected {
                return Err(ModelError::InvalidInput(format!(
                    "input shape {shape:?} needs {expected} values, got {}",
                    data.len()
                )));
            }
            if data.iter().any(|value| !value.is_finite()) {
                return Err(ModelError::InvalidInput(
                    "input contains a non-finite value".into(),
                ));
            }
            let tensor = Tensor::from_shape(shape, data)
                .map_err(|error| ModelError::InvalidInput(error.to_string()))?;
            tensors.push(tensor.into());
        }
        let outputs = self.run_raw(tensors)?;
        if outputs.len() != self.output_lengths.len() {
            return Err(ModelError::OnnxInvalid(format!(
                "runtime returned {} outputs, expected {}",
                outputs.len(),
                self.output_lengths.len()
            )));
        }
        let mut result = Vec::with_capacity(outputs.len());
        for (index, output) in outputs.iter().enumerate() {
            let view = output
                .to_plain_array_view::<f32>()
                .map_err(|error| ModelError::OnnxInvalid(error.to_string()))?;
            if view.len() != self.output_lengths[index] {
                return Err(ModelError::OnnxInvalid(format!(
                    "output {index} length mismatch: expected {}, got {}",
                    self.output_lengths[index],
                    view.len()
                )));
            }
            let data: Vec<f32> = view.iter().copied().collect();
            if data.iter().any(|value| !value.is_finite()) {
                return Err(ModelError::InvalidInput(
                    "model produced a non-finite output".into(),
                ));
            }
            result.push(data);
        }
        Ok(result)
    }
}

/// Python validate_graph requires byte-identical canonical re-encoding. Pin the
/// same layouts independently of learned values. Digests are SHA256 of
/// encode(name, {k: [0.] * len(v) for k,v in default_weights().items()}).
/// This covers IR 8, domain/opset, topology, tensor dimensions, reshape values,
/// attributes (including transB=1) and the separate action and pooled heads.
pub(crate) fn canonical_v2(bytes: &[u8], name: &str) -> Result<(), String> {
    let expected = match name {
        "project.onnx" => "530746b8692f3e7958d92c5892fd7e98ff68f26720c3bf1827f4164c33190416",
        "pair.onnx" => "3038dde130b346cc8a9a291f414bb0ddbe5344ce3b51be22102fe93636533392",
        "span.onnx" => "3fe7c54535de81721085f144063a83e92d18532c58410890fbcf543ad867d26e",
        "site.onnx" => "a1b7f98ce18e65424c9ec0b53fb413d649cdc5e4383bbdd69c5ad11119d81dbf",
        "cost.onnx" => "40f8a062f9614d47a8eb80a1aa6c145c8ec31a5c4642c134fbb7ba93c76e7b75",
        _ => return Err("unknown graph".into()),
    };
    let mut skeleton = bytes.to_vec();
    let mut model = Pb::new(bytes);
    while !model.done() {
        let (field, wire) = model.key()?;
        if (field, wire) != (7, 2) {
            model.skip(wire)?;
            continue;
        }
        let mut graph = Pb::new(model.bytes()?);
        while !graph.done() {
            let (field, wire) = graph.key()?;
            if (field, wire) != (5, 2) {
                graph.skip(wire)?;
                continue;
            }
            let mut tensor = Pb::new(graph.bytes()?);
            let mut fp32 = false;
            while !tensor.done() {
                match tensor.key()? {
                    (2, 0) => fp32 = tensor.varint()? == 1,
                    (9, 2) if fp32 => {
                        let raw = tensor.bytes()?;
                        if !raw.len().is_multiple_of(4)
                            || raw
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .any(|chunk| !f32::from_le_bytes(*chunk).is_finite())
                        {
                            return Err("invalid FP32 initializer".into());
                        }
                        let start = raw.as_ptr() as usize - bytes.as_ptr() as usize;
                        skeleton[start..start + raw.len()].fill(0);
                    }
                    (_, wire) => tensor.skip(wire)?,
                }
            }
        }
    }
    if crate::config::sha256_hex(&skeleton) != expected {
        return Err(format!("{name}: noncanonical ABI v2 layout"));
    }
    Ok(())
}
