import polars as pl

def run(df, n):
    for i in range(n):
        result = df.lazy().filter(True).agg().collect()
    return result
