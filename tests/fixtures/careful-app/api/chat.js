import OpenAI from 'openai';
import { checkLimit } from '../lib/limit.js';
import { requireUser } from '../lib/session.js';
const openai = new OpenAI();

export default async function handler(req, res) {
  const user = await requireUser(req);
  if (!(await checkLimit(user, 30))) return res.status(429).json({ error: 'Come back tomorrow' });
  const question = String(req.body.question).slice(0, 2000);
  const answer = await openai.chat.completions.create({
    model: 'gpt-5-mini',
    max_completion_tokens: 500,
    messages: [
      { role: 'system', content: 'Answer questions about mugs.' },
      { role: 'user', content: question },
    ],
  });
  res.json({ reply: answer.choices[0].message.content });
}
