import os
import boto3
import httpx
import stripe
from openai import OpenAI
from pydantic_settings import BaseSettings

class Settings(BaseSettings):
    stripe_api_key: str
    openai_api_key: str = ""

class Billing:
    def __init__(self):
        self.http = httpx.AsyncClient(timeout=10)
        self.s3 = boto3.client("s3")

    async def charge(self, amount):
        stripe.api_key = os.environ["STRIPE_API_KEY"]
        return stripe.PaymentIntent.create(amount=amount)

    async def notify(self, order):
        await self.http.post("https://api.razorpay.com/v1/orders", json=order)

    def upload(self, key, body):
        self.s3.put_object(Bucket=os.getenv("BUCKET"), Key=key, Body=body)

    async def fetch_rates(self, url):
        return await self.http.get(url)          # destination unknown

def summarize(text):
    client = OpenAI()
    return client.chat.completions.create(model="gpt-4o", messages=[{"role": "user", "content": text}])

SLACK_HOOK = "https://hooks.slack.com/services/T000/B000/XXX"

LOG_LEVEL = os.getenv("LOG_LEVEL", "info")

import acmepay
import mathy


def settle(amount):
    acmepay.AcmePay(os.environ["ACMEPAY_KEY"]).charge(amount)   # unknown SDK, network-centric
    total = mathy.add(amount, 1)                                  # in-process: not a network call
    return mathy.fetch_table("rates"), total                     # the one function that downloads


async def embed(text):
    # the same API as summarize(), reached a second way: an overlap worth a look
    async with httpx.AsyncClient() as h:
        return await h.post("https://api.openai.com/v1/embeddings", json={"input": text})
