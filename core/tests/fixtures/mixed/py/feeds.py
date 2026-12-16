import aiohttp
import requests


async def latest():
    async with aiohttp.ClientSession() as s:
        return await s.get("https://feeds.acme-news.io/latest")


def archive(day):
    return requests.get(f"https://archive.acme-news.io/{day}")
