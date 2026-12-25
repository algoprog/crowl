import { createRoot } from 'react-dom/client'
import { load } from '../lib/app'
import { Guard } from '../parts/bits'
import '../style/base.css'
import '../style/search.css'
import { Search } from './Search'

void load()
createRoot(document.getElementById('root')!).render(<Guard><Search /></Guard>)
