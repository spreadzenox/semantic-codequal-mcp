async def gather(stream):
    result = []
    async for element in stream:
        result.append(element)
    return result
