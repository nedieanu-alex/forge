import { renderPostList } from './render';
import { posts } from './posts';

export function main(): string {
  return renderPostList(posts);
}
