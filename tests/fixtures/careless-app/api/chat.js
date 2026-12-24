import OpenAI from 'openai';
const openai = new OpenAI();

export default async function handler(req, res) {
  const { messages, model } = req.body;
  const answer = await openai.chat.completions.create({ model, messages });
  res.json({ reply: answer.choices[0].message.content });
}
