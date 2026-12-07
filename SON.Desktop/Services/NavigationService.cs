// SON.Desktop/Services/NavigationService.cs — Page Navigation Implementation
//
// Architectural role in SON.Desktop:
//   - Resolves the target ViewModelBase via a DI factory delegate and invokes ViewModel lifecycle hooks
//     (`OnNavigatedFrom` / `OnNavigatedTo`) so pages refresh or pause polling cleanly on route changes.
using System;
using CommunityToolkit.Mvvm.ComponentModel;
using SON.Desktop.ViewModels;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Observable <see cref="INavigationService"/> implementation that coordinates ViewModel activation hooks.
    /// </summary>
    public class NavigationService : ObservableObject, INavigationService
    {
        private readonly Func<NavigationPage, ViewModelBase> _viewModelFactory;
        private NavigationPage _currentPage = NavigationPage.Home;
        private ViewModelBase? _currentViewModel;

        public NavigationPage CurrentPage => _currentPage;

        public ObservableObject? CurrentViewModel => _currentViewModel;

        public event EventHandler<NavigationPage>? Navigated;

        public NavigationService(Func<NavigationPage, ViewModelBase> viewModelFactory)
        {
            _viewModelFactory = viewModelFactory;
        }

        /// <summary>
        /// Switches to <paramref name="page"/>, triggering <see cref="ViewModelBase.OnNavigatedFrom"/> on the outgoing
        /// ViewModel and <see cref="ViewModelBase.OnNavigatedTo"/> on the incoming ViewModel.
        /// </summary>
        public void NavigateTo(NavigationPage page)
        {
            if (_currentPage == page && _currentViewModel != null) return;

            _currentViewModel?.OnNavigatedFrom();
            _currentPage = page;
            _currentViewModel = _viewModelFactory(page);
            _currentViewModel?.OnNavigatedTo();

            OnPropertyChanged(nameof(CurrentPage));
            OnPropertyChanged(nameof(CurrentViewModel));
            Navigated?.Invoke(this, page);
        }
    }
}

