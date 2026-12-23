import polars as pl

def run(df):
    return df.lazy().filter(True).agg().collect()
