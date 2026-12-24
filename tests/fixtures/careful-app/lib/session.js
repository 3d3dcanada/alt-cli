import { shopServer } from './server.js';

export async function requireUser(req) {
  const token = (req.headers.authorization ?? '').replace('Bearer ', '');
  const { data, error } = await shopServer.auth.getUser(token);
  if (error || !data.user) throw Object.assign(new Error('Sign in first'), { status: 401 });
  return data.user;
}

export async function requireAdmin(req) {
  const user = await requireUser(req);
  if (user.app_metadata.role !== 'admin') {
    throw Object.assign(new Error('Not yours'), { status: 403 });
  }
  return user;
}
