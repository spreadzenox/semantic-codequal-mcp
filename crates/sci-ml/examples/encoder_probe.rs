//! Measurement only: load an encoder ONNX graph with tract and time it at a few lengths.
//! `encoder_probe <model.onnx> <tokens>...`
use std::time::Instant;
use tract_onnx::prelude::*;

fn main() -> TractResult<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("model.onnx");
    let lengths: Vec<usize> = args.map(|n| n.parse().expect("length")).collect();
    let begin = Instant::now();
    let mut model = tract_onnx::onnx().model_for_path(&path)?;
    let tokens = model.symbols.sym("tokens");
    let shape: TVec<TDim> = tvec!(1.to_dim(), tokens.to_dim());
    model.set_input_fact(0, InferenceFact::dt_shape(i64::datum_type(), shape.clone()))?;
    model.set_input_fact(1, InferenceFact::dt_shape(i64::datum_type(), shape))?;
    eprintln!("parsed in {:?}", begin.elapsed());
    let model = model.into_optimized()?;
    eprintln!("optimized in {:?}", begin.elapsed());
    let model = model.into_runnable()?;
    eprintln!("runnable in {:?}", begin.elapsed());
    for n in lengths {
        let mut ids = vec![1000i64; n];
        ids[0] = 101;
        ids[n - 1] = 102;
        let ids = Tensor::from_shape(&[1, n], &ids)?;
        let mask = Tensor::from_shape(&[1, n], &vec![1i64; n])?;
        let begin = Instant::now();
        let out = model.run(tvec!(ids.into(), mask.into()))?;
        let view = out[0].to_plain_array_view::<f32>()?;
        println!(
            "{n} tokens: {:?} first {:?}",
            begin.elapsed(),
            &view.as_slice().unwrap()[..4]
        );
    }
    Ok(())
}
