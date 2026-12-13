import Stripe from "stripe";
import { S3Client, PutObjectCommand } from "@aws-sdk/client-s3";
import axios from "axios";
const { Resend } = require("resend");

const stripe = new Stripe(process.env.STRIPE_SECRET_KEY!);
const resend = new Resend(process.env["RESEND_API_KEY"]);

export class Uploader {
  private s3 = new S3Client({ region: import.meta.env.VITE_REGION });
  async put(key: string) { await this.s3.send(new PutObjectCommand({ Bucket: "b", Key: key })); }
}

export async function pay(amount: number) {
  await stripe.paymentIntents.create({ amount, currency: "usd" });
  await resend.emails.send({ to: "a@b.c" });
  const r = await fetch("https://api.openai.com/v1/chat/completions", { method: "POST" });
  return axios.get(`${process.env.API_BASE}/rates`);
}

export const apiBase = process.env.API_BASE ?? "http://localhost:3000";

import { WeatherClient } from "@acme/weather-sdk";

export async function weather(city: string) {
  return new WeatherClient().forecast(city);
}
